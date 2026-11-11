//! The file-first, two-phase GDD edit leg (SPEC §6.7.5/§6.7.6, CLAUDE.md "GDD
//! edit leg ships IN SLICE ONE"): `hylla_graph_edit` +
//! `hylla_graph_edit_{add_node,add_edge,update_metadata,remove_edge}`,
//! promoted/discarded/adopted through `hylla_gdd_{commit,abandon,resume}` —
//! `hylla_gdd_commit` being the sole commit surface. `hylla_gdd_read` is the
//! loop's read half — the live bytes a leg will anchor on, so an agent never
//! needs a builtin file tool to know what it is editing.
//!
//! This module is a thin wire-shape translation over the server-owned
//! `hylla_gdd::coordinator::Coordinator` (G2): every leg drives the ONE
//! long-lived, durable-WAL `Coordinator` living on [`crate::HyllaServer`],
//! reached via `self.gdd()`. For the `edit_region` leg it resolves the
//! caller's `node_id` to its current `Locator` (a single fresh
//! [`hylla_gdd::resolve::InMemoryLocatorResolver`] entry, since this tool
//! already knows exactly which node it is editing), drives prepare/commit
//! through the shared coordinator, then folds the returned `EditResult` back
//! into the graph as a working-band op set via
//! `hylla_gdd::reingest::reingest_intersection_working_set`, landed through one
//! atomic `advance_working_set` (DL-5/DL-9/DL-11 — mid-session in-place
//! advances + contained-child closes, no committed mint) so the graph reflects
//! the edit in the same call. Sharing one coordinator
//! is load-bearing: its `bage::session::Session` per-file lock map serializes
//! concurrent same-file edits (SPEC §6.7.6.1), which a fresh per-call session
//! could not.
//!
//! The three whole-file legs drive bage's self-contained file-lifecycle ops
//! through the same `Coordinator` seam and reflect each in the graph in the
//! same call: `create_file` mints one whole-file node (kind classified from
//! the path via bage's `Lang::for_path`); `delete_file` closes the version
//! window of every open node under the path (drift-gated — a stale
//! `expected_raw_hash` hard-rejects, touching neither disk nor graph);
//! `move_file` closes the source path's open nodes and mints a fresh
//! whole-file node at the destination (contained-node identity migration =
//! G10's rename composition). Sub-file structure of a created/moved file is a
//! separate structural-ingest concern (G3), not part of a bare whole-file leg.

use camino::{Utf8Path, Utf8PathBuf};
use futures::StreamExt as _;
use hylla_concept::handlers::corpus_concept_namespace;
use hylla_gdd::reingest::reingest_intersection_working_set;
use hylla_gdd::resolve::InMemoryLocatorResolver;
use hylla_gdd::{AppliedEdit, CoordinatorError, EditResult, Lang, ReingestError, Residue};
use hylla_model::{
    ArtifactRef, AxisWindows, ConfidenceTier, Edge, EdgeError, EdgeFamily, EdgeQuery, HashHex,
    IngestPosition, Locator, Node, NodeCore, NodeId, NodeIdBuilder, NodeQuery, Scope, Snapshot,
    SnapshotPredicate, SnapshotWindow, Validate,
};
use hylla_settings::{TrustBinding, TrustDecision};
use hylla_storage::{
    StorageError, WorkingAdvance, WorkingAdvanceConflict, WorkingClose, WorkingEdgeClose,
    WorkingEdgeConflict, WorkingEdgeOpen, WorkingOpen, WorkingSetOp, edge_content_fingerprint,
};
use rmcp::handler::server::wrapper::{Json, Parameters};
use rmcp::{tool, tool_router};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::sync::atomic::{AtomicBool, Ordering};

use crate::HyllaServer;
use crate::authority::ShadowSessionIdentity;
use crate::authority_gate::enforce_write_authority;
use crate::error::{McpError, Untrusted};

// S5 — the gated-write INVENTORY LOCK is now DERIVED from exhaustive no-wildcard
// enums, NOT a hand-maintained string array: every GDD WRITE leg MUST route
// through [`HyllaServer::enforce_write_binding`] BEFORE any trust/scope/disk/graph
// gate (D4b), and a leg added WITHOUT wiring the gate would let a lagom-BOUND
// spawn write OUTSIDE its pinned `(artifact, branch)` (the silent-authority-bypass
// class). The old `[&str; 8]` could be side-stepped by adding a 9th leg and
// simply not appending its string, leaving the matrix green. The two tag enums
// below + their no-wildcard bridges make that a COMPILE error instead.
//
// - FILE legs: [`GraphEditLeg::tag`] maps each data-bearing variant to a
//   [`GraphEditLegTag`] via a NO-WILDCARD match — a new [`GraphEditLeg`] variant
//   fails to compile until tagged, and the tag then rides
//   [`GraphEditLegTag::ALL`] through the matrix.
// - MODE-2 graph-only legs are separate `#[tool]` fns (no shared data enum), so
//   [`GraphMetaLegTag`] enumerates them as the single source the matrix iterates
//   and `drive_leg` dispatches over with a no-wildcard match — a new mode-2 tool
//   without a tag variant fails `drive_leg` to compile.
// These are a TEST-facing contract (consumed only by the matrix), hence
// `#[cfg(test)]` — no contrived prod reference forced.

/// Fieldless mirror of [`GraphEditLeg`]'s FILE-leg variants — the exhaustive
/// source the gated-write matrix derives the file half of its leg set from (S5).
#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) enum GraphEditLegTag {
    /// `edit_region`.
    EditRegion,
    /// `create_file`.
    CreateFile,
    /// `delete_file`.
    DeleteFile,
    /// `move_file`.
    MoveFile,
}

#[cfg(test)]
impl GraphEditLegTag {
    /// Every file-leg tag — the matrix iterates this (a new variant lands here).
    pub(crate) const ALL: [Self; 4] = [
        Self::EditRegion,
        Self::CreateFile,
        Self::DeleteFile,
        Self::MoveFile,
    ];

    /// The wire `leg` discriminant string.
    pub(crate) const fn wire_tag(self) -> &'static str {
        match self {
            Self::EditRegion => "edit_region",
            Self::CreateFile => "create_file",
            Self::DeleteFile => "delete_file",
            Self::MoveFile => "move_file",
        }
    }
}

/// The 4 MODE-2 graph-only write legs (`add_node`/`add_edge`/`remove_edge`/
/// `update_metadata`) — separate `#[tool]` fns with no shared data enum, so
/// enumerated HERE as the single exhaustive source the matrix drives and
/// `drive_leg` dispatches over with a no-wildcard match (S5, mode-2 half).
#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) enum GraphMetaLegTag {
    /// `add_node`.
    AddNode,
    /// `add_edge`.
    AddEdge,
    /// `remove_edge`.
    RemoveEdge,
    /// `update_metadata`.
    UpdateMetadata,
}

#[cfg(test)]
impl GraphMetaLegTag {
    /// Every mode-2 tag — the matrix iterates this (a new variant lands here).
    pub(crate) const ALL: [Self; 4] = [
        Self::AddNode,
        Self::AddEdge,
        Self::RemoveEdge,
        Self::UpdateMetadata,
    ];

    /// The wire `leg` discriminant string.
    pub(crate) const fn wire_tag(self) -> &'static str {
        match self {
            Self::AddNode => "add_node",
            Self::AddEdge => "add_edge",
            Self::RemoveEdge => "remove_edge",
            Self::UpdateMetadata => "update_metadata",
        }
    }
}

/// One gated GDD write leg — the union the matrix iterates and `drive_leg`
/// dispatches over. A no-wildcard match on either tag enum compile-forces a new
/// leg into the authority-gate matrix (S5).
#[cfg(test)]
#[derive(Clone, Copy)]
pub(crate) enum GddWriteLeg {
    /// A file-lifecycle leg (`GraphEditLeg` variant).
    File(GraphEditLegTag),
    /// A mode-2 graph-only leg.
    Meta(GraphMetaLegTag),
    /// The D5b `hylla_gdd_commit` session-commit leg — its own `#[tool]`, no
    /// shared data enum, so a single unit variant carries it into the matrix
    /// (a new stand-alone gated write tool lands here, compile-loud).
    Commit,
}

#[cfg(test)]
impl GddWriteLeg {
    /// Every gated write leg — file legs, then mode-2 legs, then the standalone
    /// commit leg; all enum-derived so a new leg is compile-forced in.
    pub(crate) fn all() -> impl Iterator<Item = GddWriteLeg> {
        GraphEditLegTag::ALL
            .into_iter()
            .map(GddWriteLeg::File)
            .chain(GraphMetaLegTag::ALL.into_iter().map(GddWriteLeg::Meta))
            .chain(std::iter::once(GddWriteLeg::Commit))
    }

    /// The wire `leg` discriminant string (for assertion messages).
    pub(crate) const fn wire_tag(self) -> &'static str {
        match self {
            Self::File(f) => f.wire_tag(),
            Self::Meta(m) => m.wire_tag(),
            Self::Commit => "gdd_commit",
        }
    }
}

/// The DECISION [`HyllaServer::trust_gate`] returns (S1): the trust check +
/// binding-match run EARLY (before a leg's reads/validation, so a `Denied`/
/// `Unknown`/mismatched-artifact leg is rejected up front), but the first-write
/// CAS is DEFERRED to [`HyllaServer::reserve`], called immediately BEFORE the
/// leg's first write. Deferring the CAS to just-before-write is load-bearing: a
/// leg that fails on a READ/validation between the gate and the write (an absent
/// endpoint, a drift-gate reject, a scope deny) never took a reserve, so it never
/// leaves a stale pin — only a genuine WRITE failure holds one (released).
#[derive(Debug)]
pub(crate) enum TofuPlan {
    /// A locator-LESS target with no filesystem path to reserve or re-check (a
    /// pure no-op, e.g. a metadata update on a node that has no file locator).
    /// A trusted repo target — bound or unbound — is a [`TofuPlan::Reservable`]
    /// instead, so its write-time authority re-check (F4) still runs.
    NoBind,
    /// A TRUSTED root the leg must reserve — either UNBOUND (the acquire TOFU-binds
    /// it) or already bound to THIS artifact (the acquire bumps the refcount so a
    /// concurrent same-artifact co-holder keeps the binding alive, F2).
    /// [`HyllaServer::reserve`] acquires just before the write. Carries BOTH the
    /// matched ancestor `root` (the granularity the refcount pins) AND the
    /// canonical write `target` (F1, sol): the acquire holds the root, but the
    /// write-time authority re-check is owed for the TARGET — a subtree deny
    /// landing deeper than `root` yet still an ancestor of `target` in the
    /// gate->reserve window must reject, which rechecking only the ancestor `root`
    /// (its own decision unchanged) would silently miss.
    Reservable {
        /// The matched trusted ANCESTOR the first-write CAS binds.
        root: Utf8PathBuf,
        /// The canonical write TARGET whose EFFECTIVE decision `reserve` rechecks.
        target: Utf8PathBuf,
    },
    /// The binding-EXEMPT corpus sentinel on a trusted root: NO first-write CAS
    /// and NO artifact-binding match (a root bound to a real artifact still accepts
    /// a corpus write), yet the trust DECISION MUST be re-checked at write time
    /// (F4) — a revoke/deny landing in the gate->write window rejects. Carries the
    /// canonical write TARGET for that DECISION-ONLY recheck (binding ignored).
    /// Rechecking the deepest-ancestor decision of the TARGET (not merely the
    /// matched root) catches a subtree-deny landing between gate and write, so
    /// this is SAFER than a root-only recheck.
    CorpusRecheck(Utf8PathBuf),
}

impl TofuPlan {
    /// The canonical write TARGET the trust gate resolved (symlinks already
    /// FOLLOWED by [`canonicalize_for_trust`]) — `None` for the locator-less
    /// [`TofuPlan::NoBind`]. Threaded into [`HyllaServer::lsp_gate`] so grammar
    /// classification keys the REAL target, never the caller's raw alias: a
    /// `module.txt -> module.py` locator is trust-checked as the Python file but
    /// would classify `Text` (exempt) off its raw extension, editing an
    /// unregistered code target with NO LSP gate (finding 8). Classifying the
    /// canonical target closes that alias bypass (extensionless / case-variant
    /// symlinks fall in the same class).
    fn target_path(&self) -> Option<&str> {
        match self {
            TofuPlan::NoBind => None,
            TofuPlan::Reservable { target, .. } | TofuPlan::CorpusRecheck(target) => {
                Some(target.as_str())
            }
        }
    }
}

/// The outcome of a first-write TOFU RESERVE (F3/DL-82 + S1 reserve-before-write):
/// [`HyllaServer::reserve`] CAS-binds the trusted ROOT to the leg's artifact
/// immediately BEFORE its first disk/graph write, so a LOSING artifact is rejected
/// pre-mutation (the S1 committed-loser-mutation fix — never bind post-write).
/// Threaded to the leg's write path:
/// - [`TofuReservation::Held`] = THIS call HOLDS a refcounted reserve on the root
///   (a fresh TOFU bind OR a same-artifact refcount bump, F2); the leg settles it
///   on completion — [`HyllaServer::release_reservation`] on a PRE-mutation
///   failure (decrement, maybe-unbind) or
///   [`HyllaServer::settle_durable_reservation`] on a durable/successful leg
///   (permanent pin);
/// - [`TofuReservation::Nothing`] = no reserve to settle (the exempt corpus
///   sentinel, or a locator-less no-op target).
#[derive(Debug)]
pub(crate) enum TofuReservation {
    /// No reserve was taken — nothing to release.
    Nothing,
    /// A fresh first-write CAS reserve was won on this root; release on failure.
    Held(Utf8PathBuf),
}

/// DL-86 U3 — RAII cancellation safety-net. An rmcp tool future ABORTED between
/// guard construction (just AFTER [`HyllaServer::reserve`] returns a held pin)
/// and [`HyllaServer::settle_reservations`] drops the leg stack WITHOUT running
/// the settle await, stranding a bumped pin — `reserve_refs > 0` forever (rivals
/// locked out until `hylla trust repair`), a post-durable abort also leaving
/// `bound_durable = 0`. The guard's [`Drop`] mirrors the settle's terminal step.
///
/// Contract: the leg wraps its held reserves the instant `reserve` returns,
/// calls [`Self::mark_landed`] BEFORE its first durable await (so an abort AT
/// that await PROMOTES, never RELEASES — the release-after-commit blocker), and
/// `settle_reservations` [`Self::disarm`]s it at entry. On Drop WITHOUT a disarm
/// — the abort path — `landed` ? settle-durable each pin : release each, spawned
/// onto the current runtime (best-effort; no runtime ⇒ a LOUD `tracing::error`).
/// Every unclean residue is conservative-safe: `reserve_refs > 0` keeps rivals
/// out, `hylla trust repair` reclaims.
///
/// COVERAGE (honest): guard-construction→settle. NOT covered (residual, AF
/// DropGuard-4/6, dedicated RISKY unit): a future abort parked INSIDE `reserve`
/// (between the `acquire_first_write` ref-bump and `reserve`'s return — the
/// recheck awaits + the multi-reserve second-acquire await), or INSIDE `settle`'s
/// own per-reserve awaits AFTER its entry-disarm. Both are UNREACHABLE on the
/// local sync-in-poll adapter (those awaits never park) and crash-equivalent
/// under a parking adapter (Nebula seam). Closing them needs the guard BORN
/// inside `reserve` holding the pin across its awaits — a restructure of the
/// S1/F2/F3 reserve/recheck logic, out of this pass's scope.
///
/// Design (b) of the DL-86 fork (zero schema cost): process-death is ALREADY
/// conservative-safe (refcount design, no boot auto-reap), so this closes ONLY
/// the in-process future-abort class — no reintroduced auto-repair machinery.
struct ReservationGuard {
    /// The wired trust gate (cloned `Arc`-backed handle), or `None` when no trust
    /// store is wired — then every reservation is [`TofuReservation::Nothing`]
    /// and Drop is a no-op.
    gate: Option<crate::TrustGate>,
    /// The `(artifact_id, branch)` whose refcount every held reserve pins.
    artifact: ArtifactRef,
    /// The reserves this leg holds (one for single legs, two for `move_file` /
    /// `update_metadata`). Moved in; `settle_reservations` reads them back so the
    /// guard stays the single owner.
    reservations: Vec<TofuReservation>,
    /// Set at the leg's FIRST durable mutation (disk bytes / graph fold / git
    /// commit): an abort Drop then PROMOTES (settle-durable) instead of releasing,
    /// so a landed edit's pin is never handed to a rival.
    landed: AtomicBool,
    /// Set by `settle_reservations` at entry: a disarmed guard's Drop is a no-op
    /// (the normal settle already ran, or is running, the terminal decision).
    settled: AtomicBool,
}

impl ReservationGuard {
    /// Wraps a leg's held reserves for cancellation safety (armed until
    /// [`Self::disarm`]). `gate` is the server's [`HyllaServer::trust`] clone
    /// (`None` = no trust wired ⇒ Drop no-op).
    fn new(
        gate: Option<crate::TrustGate>,
        artifact: ArtifactRef,
        reservations: Vec<TofuReservation>,
    ) -> Self {
        Self {
            gate,
            artifact,
            reservations,
            landed: AtomicBool::new(false),
            settled: AtomicBool::new(false),
        }
    }

    /// Records that a DURABLE mutation landed — a subsequent abort Drop must now
    /// PROMOTE (settle-durable) each held pin, never release it to a rival.
    fn mark_landed(&self) {
        self.landed.store(true, Ordering::SeqCst);
    }

    /// Disarms the Drop safety-net: the normal settle owns the terminal decision
    /// from here, so the guard's Drop becomes a no-op. Called at
    /// `settle_reservations` entry BEFORE any await.
    fn disarm(&self) {
        self.settled.store(true, Ordering::SeqCst);
    }

    /// The held reserves (`settle_reservations` iterates these).
    fn reservations(&self) -> &[TofuReservation] {
        &self.reservations
    }

    /// The pinned artifact (`settle_reservations` settles against it).
    fn artifact(&self) -> &ArtifactRef {
        &self.artifact
    }
}

impl Drop for ReservationGuard {
    fn drop(&mut self) {
        // Disarmed (the normal settle ran / is running the terminal decision), or
        // no trust wired (every reservation is `Nothing`): nothing to clean up.
        if self.settled.load(Ordering::SeqCst) {
            return;
        }
        let Some(gate) = self.gate.take() else {
            return;
        };
        let landed = self.landed.load(Ordering::SeqCst);
        // Remediation is landed-conditioned (finding 9): after the bytes/graph
        // LANDED, the swallowed reserve sits at `reserve_refs > 0, bound_durable
        // = 0` — exactly the shape `hylla trust repair` NULLs (migrate.rs
        // `repair_stale_reserves`), which would hand a durably-mutated root to a
        // rival. A landed swallow must be recovered by PROMOTING to durable, never
        // by `repair`. Only a pre-mutation (`!landed`) reserve is repair-safe.
        let remediation = if landed {
            "recover by promoting this reserve to DURABLE (it carries LANDED mutation: \
             reserve_refs > 0, bound_durable = 0) — do NOT run `hylla trust repair`, which \
             nulls a bound_durable=0 binding and would hand the mutated root to a rival"
        } else {
            "conservative-safe reserve_refs > 0 residue; reclaim via `hylla trust repair`"
        };
        let artifact = self.artifact.clone();
        let reservations = std::mem::take(&mut self.reservations);
        // Drop is SYNC; the release/settle are async driver calls — spawn them
        // onto the current runtime. rmcp aborts a tool future FROM a runtime
        // worker, so `try_current` succeeds on the real cancellation path.
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                // Cleanup is DEFERRED to a spawned task (Drop is sync, the settle
                // is async). Signal the intent up front: a spawn accepted during
                // runtime SHUTDOWN may never be polled, so the JoinHandle is
                // deliberately not tracked (a Drop cannot await it) — this warn is
                // the only operator signal on that swallow path. The residue is
                // still conservative-safe (`reserve_refs > 0` keeps rivals out;
                // `hylla trust repair` reclaims), same as the no-runtime branch.
                tracing::warn!(
                    artifact_id = %self.artifact.artifact_id,
                    branch = %self.artifact.branch,
                    landed,
                    remediation,
                    "reservation guard aborted; spawning best-effort trust-reserve \
                     cleanup (untracked — a runtime-shutdown swallow leaves a reserve \
                     residue; remediation is landed-conditioned, see field)"
                );
                handle.spawn(cleanup_orphaned_reserves(
                    gate,
                    artifact,
                    reservations,
                    landed,
                ));
            }
            // No runtime (guard dropped outside async, e.g. a sync test teardown):
            // cannot spawn. The residue is crash-equivalent + conservative-safe.
            Err(_) => {
                tracing::error!(
                    artifact_id = %self.artifact.artifact_id,
                    branch = %self.artifact.branch,
                    landed,
                    remediation,
                    "reservation guard dropped after a future abort with NO tokio runtime to \
                     spawn cleanup; held trust reserve refs leak (reserve_refs > 0 keeps rivals \
                     out — remediation is landed-conditioned, see field)"
                );
            }
        }
    }
}

/// Drop-time cleanup for an aborted [`ReservationGuard`]: mirrors
/// [`HyllaServer::settle_reservations`]'s per-reserve terminal step — a LANDED
/// leg PROMOTES each held pin to durable ([`crate::TrustGate::settle_durable`]),
/// an un-landed (pre-mutation) abort RELEASES each
/// ([`crate::TrustGate::release_write`]). Best-effort: a driver error (incl. a
/// fail-loud `TrustReleaseNotHeld` on a racing double-settle) is emitted as a
/// `tracing::error` and swallowed — the abort already unwound the leg with no
/// caller to propagate to, and `reserve_refs > 0` still protects the binding.
async fn cleanup_orphaned_reserves(
    gate: crate::TrustGate,
    artifact: ArtifactRef,
    reservations: Vec<TofuReservation>,
    landed: bool,
) {
    let id = artifact.artifact_id.as_str();
    for reservation in &reservations {
        let TofuReservation::Held(root) = reservation else {
            continue;
        };
        let result = if landed {
            gate.settle_durable(root, id).await
        } else {
            gate.release_write(root, id).await
        };
        if let Err(e) = result {
            // Remediation is landed-conditioned (finding 9): a FAILED settle_durable
            // on a LANDED leg leaves `reserve_refs > 0, bound_durable = 0` over a
            // DURABLY-mutated root — the exact shape `hylla trust repair` NULLs
            // (migrate.rs `repair_stale_reserves`), which would hand the mutated root
            // to a rival. Recover a landed failure by PROMOTING to durable; only a
            // pre-mutation (`!landed`) release failure is repair-safe. Must match the
            // Drop-path remediation strings (`ReservationGuard::drop`) — the two
            // signals cannot contradict on the same abort.
            let remediation = if landed {
                "recover by promoting this reserve to DURABLE (it carries LANDED mutation: \
                 reserve_refs > 0, bound_durable = 0) — do NOT run `hylla trust repair`, which \
                 nulls a bound_durable=0 binding and would hand the mutated root to a rival"
            } else {
                "conservative-safe reserve_refs > 0 residue; reclaim via `hylla trust repair`"
            };
            tracing::error!(
                root = %root,
                artifact_id = %id,
                branch = %artifact.branch,
                landed,
                source = %e,
                remediation,
                "orphaned-reserve cleanup after a future abort failed (best-effort; \
                 reserve_refs may remain > 0 — remediation is landed-conditioned, see field)"
            );
        }
    }
}

/// D7/D8 release-on-failure symmetry for the S2 session-identity band pin
/// (`gdd_sessions`), mirroring [`ReservationGuard`]'s trust-reserve lifecycle.
///
/// [`HyllaServer::enforce_write_session`] binds a working band to its FIRST
/// writing identity BEFORE the write lands (the bind MUST precede the write to
/// detect the DL-84 S2 clobber). Without a release, a REFUSED first write
/// (untrusted repo, unknown node, missing LSP, scope, drift, rival CAS) left a
/// DURABLE pin on a band with NO open rows — permanently rejecting the next
/// legitimate rival session on that band (band poisoning). This guard clears the
/// pin unless the write LANDED, closing the asymmetry.
///
/// INERT (`pin: None`) for a `Matched` continuation, whose landed rows still
/// need the pin, or for NO trust store. Unbound owners also bind. Only a `Bound` first
/// write arms it: a rival that hits [`SessionBind::Conflict`](hylla_settings::SessionBind::Conflict) never constructs an
/// armed guard, so it can NEVER clear the victim's pin.
struct SessionPinGuard {
    /// `Some((gate, artifact, band, generation))` ONLY when THIS call newly BOUND
    /// the band — the sole state whose failure must clear the pin. `None` = inert.
    /// The `generation` is the owner token this bind claimed; the release clears
    /// GENERATION-CONDITIONED (finding 3) so a stale async drop-clear can never
    /// erase a same-identity successor's live pin (which re-stamped a fresh
    /// generation via [`SettingsDb::gdd_session_bind_or_check`](hylla_settings::SettingsDb::gdd_session_bind_or_check)'s atomic claim).
    pin: Option<(crate::TrustGate, ArtifactRef, i64, i64)>,
    /// Exact durable base returned by the atomic ownership claim.
    base: Option<Snapshot>,
}

impl SessionPinGuard {
    /// A no-op guard: this call did not newly bind (continuation / no trust),
    /// so there is no first-write pin to release. A `Matched` continuation
    /// is INERT here: its atomic generation re-stamp already superseded any earlier
    /// binder's captured generation (that is the protective action), and its own
    /// failure must NOT clear a pin whose ORIGINAL binder may hold landed rows.
    fn inert() -> Self {
        Self {
            pin: None,
            base: None,
        }
    }

    /// Arms the guard: THIS call bound `(artifact, band)`'s session pin at
    /// `generation`, so a non-landing failure must clear it (conditioned on that
    /// generation).
    fn bound(gate: crate::TrustGate, artifact: ArtifactRef, band: i64, generation: i64) -> Self {
        Self {
            pin: Some((gate, artifact, band, generation)),
            base: None,
        }
    }

    fn with_base(mut self, base: Snapshot) -> Self {
        self.base = Some(base);
        self
    }

    /// Terminal settle (DETERMINISTIC, mirrors [`HyllaServer::settle_reservations`]'s
    /// per-reserve step): `retain` = the write landed (Ok or durable) ⇒ KEEP the
    /// pin for the session's open rows; `!retain` ⇒ CLEAR it so a refused/failed
    /// first write never poisons the band. Consumes the guard (Drop then no-op).
    /// A driver clear-failure is a best-effort `tracing::warn` (the leg's own
    /// error stays primary; a stale pin is reclaimable, never silent).
    async fn settle(mut self, retain: bool) {
        let Some((gate, artifact, band, generation)) = self.pin.take() else {
            return;
        };
        if retain {
            return;
        }
        if let Err(e) = gate
            .session_clear_generation(&artifact, band, generation)
            .await
        {
            tracing::warn!(
                artifact_id = %artifact.artifact_id,
                branch = %artifact.branch,
                band,
                generation,
                source = %e,
                "gdd session pin clear after a refused/failed first write failed \
                 (stale pin retained; the next rival on this band is spuriously \
                 blocked until `hylla trust repair`-adjacent cleanup)"
            );
        }
    }
}

impl Drop for SessionPinGuard {
    fn drop(&mut self) {
        // Fires with the guard still ARMED (a newly-`Bound` first write) whenever
        // `settle` was NOT reached: (a) a CANCELLATION abort (the future dropped
        // mid-leg), OR (b) an early-`?` REFUSAL between `enforce_write_session` and
        // the leg's `settle_write` (stale-band / trust / lsp / unknown-node /
        // reserve-loss) — for these the ARMED guard must ALSO clear the pin (a
        // refused first write must not poison the band). Both are fail-CLOSED: the
        // clear is best-effort + idempotent + GENERATION-CONDITIONED (finding 3),
        // so a DELAYED spawn cannot erase a same-identity successor's live pin — a
        // successor's continuation re-stamped a fresh generation, so this stale
        // `generation`-scoped delete no-ops. A leaked pin only spuriously BLOCKS the
        // next rival (never a silent clobber). The Ok/durable path always `settle`s
        // first, which `take`s the pin so this is a no-op there.
        let Some((gate, artifact, band, generation)) = self.pin.take() else {
            return;
        };
        match tokio::runtime::Handle::try_current() {
            Ok(handle) => {
                tracing::warn!(
                    artifact_id = %artifact.artifact_id,
                    branch = %artifact.branch,
                    band,
                    generation,
                    "session-pin guard dropped ARMED before settle (leg refused via \
                     early `?` OR future abort); spawning best-effort generation- \
                     conditioned first-write pin clear (untracked — a runtime-shutdown \
                     swallow leaves a reclaimable stale pin that only blocks the next \
                     rival)"
                );
                handle.spawn(async move {
                    if let Err(e) = gate
                        .session_clear_generation(&artifact, band, generation)
                        .await
                    {
                        tracing::error!(
                            artifact_id = %artifact.artifact_id,
                            branch = %artifact.branch,
                            band,
                            generation,
                            source = %e,
                            "orphaned session-pin clear after a future abort failed \
                             (best-effort; stale pin reclaimable)"
                        );
                    }
                });
            }
            Err(_) => {
                tracing::error!(
                    artifact_id = %artifact.artifact_id,
                    branch = %artifact.branch,
                    band,
                    generation,
                    "session-pin guard dropped after a future abort with NO tokio \
                     runtime to spawn the pin clear; a stale first-write pin leaks \
                     (reclaimable — spuriously blocks the next rival on this band)"
                );
            }
        }
    }
}

/// Every `hylla_graph_edit` failure mode.
#[derive(Debug, thiserror::Error)]
pub(crate) enum GddToolError {
    /// A direct `hylla-storage` call (node lookup or the reingest write)
    /// failed.
    #[error(transparent)]
    Storage(#[from] hylla_storage::StorageError),
    #[error(transparent)]
    PublicationPosition(#[from] hylla_model::TemporalError),
    /// A `hylla-model` invariant rejected the request: `ArtifactRef::new` on
    /// an empty `artifact_id`/`branch`, or a non-forward
    /// [`hylla_model::SnapshotWindow::close`] when closing a whole-file leg's
    /// node windows.
    #[error(transparent)]
    Model(#[from] hylla_model::ModelError),
    /// The target node's `kind` is not writable under the caller's scope
    /// binding, OR the target repo path is not `Trusted` (DL-1/DL-10/DL-12) —
    /// both reuse [`McpError`]'s canonical typed shapes (`out-of-scope-write`,
    /// `trust_required`) rather than locally-duplicated variants, so their
    /// wire mapping stays single-sourced in `error.rs`.
    #[error(transparent)]
    Scope(#[from] McpError),
    /// The persisted trust lookup itself failed (settings.db driver error, or
    /// a canonicalized path that is somehow root/relative — both fail LOUD, an
    /// unverifiable trust answer is never coerced to `Trusted`).
    #[error(transparent)]
    Trust(#[from] hylla_settings::SettingsError),
    /// Canonicalizing a leg's target path (to close the symlink escape BEFORE
    /// the lexical trust check, DL-12) failed for a reason other than the leaf
    /// not yet existing (which the gate tolerates by anchoring on the existing
    /// parent). The path cannot be safely trust-checked, so the leg fails LOUD
    /// rather than proceeding against an unresolved path.
    #[error("cannot canonicalize target path {path:?} for the trust check: {source}")]
    TrustPath {
        /// The raw path that could not be canonicalized.
        path: String,
        /// The underlying IO failure.
        #[source]
        source: std::io::Error,
    },
    /// A root-relative locator (DL-348 item 4) reached a disk leg for an
    /// artifact this machine has no recorded checkout for. The corpus names no
    /// directory by design, so there is nothing to resolve the path against and
    /// the leg refuses rather than resolving against this process's `cwd` —
    /// which is exactly the machine-dependent binding the ruling removed.
    #[error(
        "no checkout recorded for {artifact} on this machine, so its root-relative paths cannot be located; ingest it here first"
    )]
    ArtifactRootUnknown {
        /// `artifact_id@branch` that has no `artifact_roots` row.
        artifact: String,
    },
    /// A disk leg needed the recorded checkout but this server holds no
    /// settings.db to read one from. DISTINCT from
    /// [`GddToolError::ArtifactRootUnknown`]: the row is not missing, the STORE
    /// is, and telling an operator to re-ingest would name a fix that cannot
    /// work.
    #[error(
        "this server holds no settings.db, so the checkout {artifact}'s root-relative paths resolve against cannot be read"
    )]
    ArtifactRootStoreUnavailable {
        /// `artifact_id@branch` the leg was for.
        artifact: String,
    },
    /// A file leg's caller path is not a plain artifact-root-relative path.
    /// Accepting an absolute one would mint an absolute path id into the graph;
    /// accepting `..` would give one file two ids, or name a file outside the
    /// artifact.
    #[error("path {path:?} must be a file path relative to the artifact root: {reason}")]
    PathNotRootRelative {
        /// The path as the caller sent it.
        path: String,
        /// Which rule it broke.
        reason: &'static str,
    },
    /// The leg names an env file (`.env`, any `*.env` or any `.env.*`),
    /// directly or through a symlink (DL-405, DL-408). Its bytes may be
    /// secrets: a GDD write folds what it writes into the graph and a GDD read
    /// hands them to the caller, so no leg reads or writes one. Refused before
    /// any read or write. `.env.example` is not barred.
    #[error(
        "{path:?} is an env file (`.env`, `*.env` or `.env.*`), which GDD never reads or writes: it may hold secrets. Only `.env.example` is allowed. Nothing was read or written"
    )]
    EnvPath {
        /// The path as the caller sent it, or as the node's locator names it.
        path: String,
    },
    /// A root-relative caller path resolves, through a symlink, to a file outside
    /// the artifact's recorded checkout. The trust table alone cannot catch
    /// this when the symlink target is ALSO trusted.
    #[error("path {path:?} resolves to {resolved}, outside the artifact root {root}")]
    PathEscapesArtifactRoot {
        /// The path as the caller sent it.
        path: String,
        /// Where it actually resolves.
        resolved: String,
        /// The recorded checkout it must stay inside.
        root: String,
    },
    /// The target node has no [`hylla_model::Locator`] — it is not
    /// byte-addressable (e.g. a PDF page, SPEC §6.6), so there is no region
    /// a file-leg edit can anchor against.
    #[error("node `{0}` has no locator to edit (not byte-addressable)")]
    NotByteAddressable(String),
    /// `hylla_gdd_read` could not produce the target's live bytes: the file is
    /// unreadable, not UTF-8, or the node's locator span reaches past its end
    /// (stale offsets). LOUD — a read that silently truncated or lossily decoded
    /// would hand an agent a region it cannot edit back.
    #[error("cannot read {path:?}: {source}")]
    ReadFailed {
        /// The canonical path whose bytes could not be produced.
        path: String,
        /// The underlying IO failure.
        #[source]
        source: std::io::Error,
    },
    /// `bage::session::Session` rejected the edit as a region_hash OCC
    /// conflict — the region's live content no longer matches what the
    /// locator anchored against.
    #[error("region_hash conflict for {path:?}: {reason}")]
    RegionConflict { path: String, reason: String },
    /// Any other `Coordinator`/`Session` failure (format/lint/parse/IO/WAL)
    /// the shared edit-session surfaced; bage undid the op, so the disk is as
    /// the op found it — unless the message says `left behind`, which names
    /// each path or intent the undo could not finish.
    #[error("gdd session error: {0}")]
    Session(String),
    /// The change LANDED on disk, bage then failed clearing its WAL intent,
    /// and the graph was not folded. Recovery keeps the change. Carries its
    /// own tag because the recovery is the opposite of a reject's: the caller
    /// owns a durable mutation to reconcile, not a retry.
    #[error("edit landed on {path:?} but the graph was not updated: {reason}")]
    PostEditWalDangling {
        /// The file whose new bytes landed.
        path: String,
        /// The coordinator's report, naming the WAL failure.
        reason: String,
    },
    /// Folding the landed `EditResult` back into the node's locator failed.
    #[error(transparent)]
    Reingest(#[from] ReingestError),
    /// DL-5/DL-11: the graph-leg WORKING-BAND compare-and-set rejected the
    /// intersection fold. Between the pre-edit graph read and the atomic
    /// [`hylla_storage::Storage::advance_working_set`], one of the edited file's
    /// open rows drifted its working snapshot / `region_hash`, was evicted, or
    /// broke the one-open-row invariant. Branched from the typed
    /// [`WorkingAdvanceConflict`] discriminant (never string-matched); the file
    /// edit already landed on disk, so the graph fold is refused LOUD rather
    /// than silently orphaning it — the caller re-resolves against current state
    /// and retries.
    #[error("graph-leg working-advance conflict on node {id}: {conflict}")]
    WorkingAdvance {
        /// The node whose open row failed the working-band compare-and-set.
        id: NodeId,
        /// The typed, branchable conflict discriminant.
        conflict: WorkingAdvanceConflict,
    },
    /// A `delete_file`/`move_file` `expected_raw_hash` no longer matched the
    /// live bytes — bage refused to discard/relocate content the caller did
    /// not see. Hard reject: neither disk nor graph is touched (SPEC §8.1).
    #[error("raw_hash drift for {path:?}: live bytes no longer match expected")]
    Drift { path: String },
    /// A `create_file` (or `move_file` destination) path already exists —
    /// bage never clobbers.
    #[error("target already exists: {path:?}")]
    Exists { path: String },
    /// A `delete_file`/`move_file` source path does not exist.
    #[error("target does not exist: {path:?}")]
    NotFound { path: String },
    /// F3: a whole-file leg encountered an OPEN node whose working band is
    /// AHEAD of the artifact's committed head band — a structurally impossible
    /// state (an open row can only live in the current committed band or a
    /// working sub-seq WITHIN it, never a band the artifact has not committed
    /// to). Fail LOUD naming the mismatch rather than the old
    /// `filter(band == head)` that SILENTLY dropped the row from the
    /// next-working seq computation and could mint a colliding snapshot.
    #[error("node {id} sits in working band {node_band}, ahead of artifact head band {head_band}")]
    BandAhead {
        /// The node whose band is ahead of head.
        id: NodeId,
        /// The offending node's committed band index.
        node_band: i64,
        /// The artifact's current committed head band.
        head_band: i64,
    },
    /// D3 mode-2 EDGE leg: the working-band compare-and-set rejected an
    /// `EdgeOpen`/`EdgeClose` fold — the edge identity drifted its working
    /// snapshot / `edge_content_fingerprint`, already had an open row an open
    /// refuses to clobber, OR (`remove_edge`) matched a COMMITTED open edge row
    /// (`CommittedClose`) the mint-only lifecycle cannot close this MVP phase.
    /// Branched from the typed [`WorkingEdgeConflict`] discriminant (never
    /// string-matched); the edge counterpart of [`Self::WorkingAdvance`]
    /// (edges anchor on `content_hash`, never a `region_hash`).
    #[error("graph-leg working-edge conflict on edge {from} -> {to} ({edge_family}): {conflict}")]
    WorkingEdge {
        /// Source endpoint of the edge identity that failed the CAS.
        from: NodeId,
        /// Target endpoint of the edge identity that failed the CAS.
        to: NodeId,
        /// Structural family of the edge identity.
        edge_family: EdgeFamily,
        /// Dependency verb of the edge identity (`None` off `DependsOn`).
        relation_kind: Option<String>,
        /// The typed, branchable conflict discriminant (`Box`ed to keep this
        /// error under the `result_large_err` budget, mirroring
        /// [`StorageError::WorkingEdgeAdvance`]).
        conflict: Box<WorkingEdgeConflict>,
    },
    /// A mode-2 `add_edge`/`remove_edge` named an `edge_family` token no
    /// [`EdgeFamily::from_token`] recognizes — a typed fail-loud reject rather
    /// than a silent default family.
    #[error("unknown edge_family token {token:?} (expected contains|depends_on|defines_value_of)")]
    UnknownEdgeFamily {
        /// The unrecognized wire token.
        token: String,
    },
    /// A mode-2 `add_edge` named a `confidence_tier` token no
    /// [`ConfidenceTier`] recognizes — typed fail-loud, never a silent bucket.
    #[error("unknown confidence_tier token {token:?} (expected EXTRACTED|INFERRED|AMBIGUOUS)")]
    UnknownConfidenceTier {
        /// The unrecognized wire token.
        token: String,
    },
    /// A mode-2 `add_edge` failed the family/relation_kind invariant
    /// ([`Edge::validate`]) — a `depends_on` with no verb, or a verb on a
    /// non-`depends_on` family.
    #[error(transparent)]
    Edge(#[from] EdgeError),
    /// A mode-2 `update_metadata` supplied neither `name` nor `content` — a
    /// no-op update is a caller bug, not a silent success.
    #[error("update_metadata requires at least one of name/content")]
    EmptyMetadataUpdate,
    /// A mode-2 leg passed `corpus: true` AND an `artifact_id`/`branch` — the
    /// two scope selectors conflict. Fail-loud (no silent precedence) per the
    /// DL-70 r5 shared resolution.
    #[error("corpus:true conflicts with an explicit artifact_id/branch")]
    CorpusScopeConflict,
    /// A mode-2 leg (`corpus: false`) omitted `artifact_id` or `branch` — an
    /// artifact-scoped leg requires both.
    #[error("artifact-scoped leg requires both artifact_id and branch")]
    MissingArtifactScope,
    /// D4c (AF22/sol MAJOR-3 fix): a GDD write named an `artifact_id` that does
    /// NOT match the artifact the (canonical, trusted) target root is BOUND to
    /// (TOFU or explicit `trust_bind`). Refused BEFORE any disk/graph mutation —
    /// a trusted `repo_path` no longer grants writing ANY artifact's rows, only
    /// the one that root is pinned to. Branch is deliberately OUT of the binding
    /// key (DL-82): the mismatch is on `artifact_id` alone. Names BOTH the bound
    /// and the requested artifact so the caller sees exactly which pin it
    /// violated. A trusted-but-UNBOUND root instead TOFU-records the requested
    /// artifact and proceeds (first-write-wins), never reaching this variant.
    #[error(
        "trust-binding-mismatch: trusted root {root:?} is bound to artifact {bound_artifact:?}, not the requested {requested_artifact:?}"
    )]
    TrustBindingMismatch {
        /// The canonical trusted root whose binding was violated.
        root: String,
        /// The `artifact_id` that root is pinned to.
        bound_artifact: String,
        /// The `artifact_id` the refused write named.
        requested_artifact: String,
    },
    /// D5b `hylla_gdd_commit`: the target `repo_path` is not a git worktree
    /// (gix `open` failed, or the repo is bare). A commit must stage from a
    /// worktree, so an absent one fails LOUD before any promotion.
    #[error("not a git worktree: {path:?}")]
    NotAGitRepo {
        /// The repo path that failed to open as a worktree.
        path: String,
    },
    /// D5b `hylla_gdd_commit`: a gix object-db / ref / tree / index / status op
    /// failed. gix surfaces a dozen distinct error types across the commit
    /// pipeline; they collapse to ONE variant carrying the `stage` + rendered
    /// message (message = provenance only — the caller branches on the VARIANT,
    /// never string-matches the text), mirroring [`Self::Session`]'s
    /// bage-collapse idiom.
    #[error("git {stage} failed: {detail}")]
    Git {
        /// Which pipeline stage produced the failure (`status`/`commit`/…).
        stage: &'static str,
        /// The rendered gix error (provenance; never matched on). Named `detail`
        /// (not `source`) so thiserror does not treat this `String` as a nested
        /// `std::error::Error` source.
        detail: String,
    },
    /// D5b `hylla_gdd_commit`: the worktree carries dirty paths OUTSIDE the
    /// session's touched set — committing them would launder unreviewed changes
    /// into the promoted snapshot. Fail LOUD listing them; the caller cleans
    /// them or re-invokes with `allow_dirty:true` (which STILL stages only the
    /// session paths, never the laundered ones). Mirrors the ingest
    /// dirty-tree-reject idiom (DL-82 ruling 4).
    #[error("dirty tree: {} path(s) outside the session working set: {paths:?}", paths.len())]
    DirtyTree {
        /// The repo-relative dirty paths not attributable to this session.
        paths: Vec<String>,
    },
    /// D5b/D5c `hylla_gdd_commit`: NO open working-band row of ANY kind exists
    /// for the session — no file node AND (D5c) no locator-less graph node/edge.
    /// Promoting an empty band would mint a phantom committed version, so it
    /// fails LOUD rather than advancing head silently. Also the guard that makes
    /// a DOUBLE commit a no-op reject (after a success the band's rows are
    /// committed, so the second call finds no working rows) — distinct from the
    /// orphan RETRY path, whose working rows are still open (promote rolled back).
    #[error("nothing to commit: no open working-band rows for artifact {artifact:?}")]
    NothingToCommit {
        /// The artifact whose working band held no committable rows.
        artifact: String,
    },
    /// D5b `hylla_gdd_commit`: no git author/committer identity is wired
    /// ([`crate::HyllaServer::with_commit_identity`], from hylla-config).
    /// `commit_as` stamps an EXPLICIT signature (never a gitconfig read), so an
    /// unset identity is a fail-loud reject, NEVER a silent default.
    #[error("commit identity unset: hylla-config git identity (name/email) required")]
    CommitIdentityUnset,
    /// D5b `hylla_gdd_commit`: the commit message was empty / whitespace-only. A
    /// blank message is a caller bug (a promoted version must carry a provenance
    /// message), not a silent empty-message commit.
    #[error("empty commit message: hylla_gdd_commit requires a non-blank message")]
    EmptyCommitMessage,
    /// D5b `hylla_gdd_commit`: the git commit LANDED but the storage
    /// [`hylla_storage::Storage::promote_working`] promotion that records its
    /// hash->ordinal mapping FAILED — an orphan commit now exists on the branch.
    /// Carries the commit hash so a RETRY is idempotent: re-invoking finds the
    /// worktree clean (target tree == HEAD tree), REUSES this hash without
    /// recommitting, and the write-once mapping records on the retry's promote.
    #[error(
        "promote after commit {commit} failed (orphan commit — retry with the same call is idempotent): {source}"
    )]
    PromoteAfterCommit {
        /// The landed git commit hash (retry reuses it, never recommits).
        commit: String,
        /// The underlying promote failure.
        #[source]
        source: hylla_storage::StorageError,
    },
    /// D5b `hylla_gdd_commit`: the git worktree's checked-out branch does NOT
    /// match the `branch` the commit targets (or HEAD is DETACHED). The commit
    /// lands on git's currently-checked-out ref, but the hash->ordinal mapping
    /// is recorded under the artifact's `(artifact_id, branch)` key — a mismatch
    /// would silently desync the graph branch from git (the promoted snapshot's
    /// commit would live on a DIFFERENT git branch, or an orphaned detached
    /// commit lost on the next checkout). Fail LOUD BEFORE staging: the operator
    /// checks out the target branch, or names the branch actually checked out.
    /// `actual` is `None` for a detached HEAD (no branch ref to land on).
    #[error(
        "git branch mismatch: worktree HEAD is on {actual:?} but the commit targets branch {expected:?}"
    )]
    GitBranchMismatch {
        /// The `branch` the commit (and its hash->ordinal mapping) targets.
        expected: String,
        /// The git worktree's checked-out branch short-name, or `None` if HEAD
        /// is detached.
        actual: Option<String>,
    },
    /// D5b `hylla_gdd_commit`: the session's net disk bytes equal the committed
    /// tree (an edit-then-revert) AND the working rows carry NO graph delta, so the
    /// git leg REUSED HEAD's hash — and that hash is ALREADY recorded in the
    /// write-once `snapshot_versions` mapping. Promoting now would map ONE git
    /// commit to TWO committed ordinals (a non-injective hash->ordinal mapping that
    /// silently masks `as_of git_hash` first-match temporal resolution) for ZERO
    /// gain. Fail LOUD with ZERO promote. DISTINCT from (a) the orphan-RETRY path,
    /// whose reused hash is NOT yet mapped (its promote never succeeded) — that
    /// path proceeds and records the mapping; and (b) a byte-unchanged session that
    /// DOES carry a graph delta (`update_metadata` on a located node, add/remove
    /// edge) — that promotes HASHLESS instead (see `session_has_graph_delta`),
    /// never rejected here.
    #[error(
        "no-op session: net bytes unchanged; commit {commit} already maps to committed snapshot \
         {snapshot} — nothing new to promote"
    )]
    NoOpSession {
        /// The reused (already-recorded) HEAD commit hash.
        commit: String,
        /// The committed snapshot (packed `i64`) that hash already maps to.
        snapshot: i64,
    },
    /// D5b `hylla_gdd_commit`: minting a NEW commit onto a git HEAD whose hash is
    /// NOT in the artifact's `snapshot_versions` mapping WHILE the artifact
    /// already HAS mapped history — HEAD is an ORPHAN (a prior commit whose
    /// promote failed, then further edits changed the tree so the idempotent
    /// tree==base retry can no longer reuse it — sol MINOR) or an EXTERNAL commit
    /// (reconcile territory, HYLLA.md). Building the new version on it would bury
    /// the unmapped commit permanently (`as_of git_hash:<orphan>` resolves
    /// `GitHashNotFound` forever). Fail LOUD: reconcile/abandon the orphan first,
    /// never silently forfeit its hash->ordinal mapping. (The FIRST-ever commit
    /// on a repo with NO hylla mapping history is exempt — a legitimate initial
    /// or on-external-base commit — so this fires only once mapped history
    /// exists.)
    #[error(
        "git HEAD {head} is not in the artifact's snapshot_versions mapping (orphan/external \
         commit) — reconcile it before committing a new version onto it"
    )]
    UnmappedGitHead {
        /// The unmapped HEAD commit hash the new commit would be parented on.
        head: String,
    },
    /// F2 (sol r3 finding 4): a write leg SUCCEEDED (its mutation LANDED durably),
    /// but promoting the in-flight reserve to the permanent durable TOFU pin
    /// ([`TrustGate::settle_durable`](crate::TrustGate::settle_durable)) failed with a driver error. Durability
    /// establishment is a CORRECTNESS step, never best-effort — so this surfaces
    /// LOUD instead of being swallowed behind a reported success. The mutation is
    /// NOT rolled back (it is durable), and the binding is RETAINED (the leg's
    /// `reserve_refs` stays `> 0`, which blocks the unbind guard; there is no boot
    /// auto-reap) — so rivals are LOCKED OUT and there is NO authority hole while
    /// the row sits `reserve_refs > 0, bound_durable = 0`.
    ///
    /// Recovery (sol r3 re-QA finding 7): do NOT run `hylla trust repair` for this
    /// root — repair NULLs the `artifact_id` of every `bound_durable = 0` row (it
    /// cannot tell a crashed pre-write lease from this durably-WRITTEN-but-unsettled
    /// one), which would hand a root this artifact wrote under to a rival. The pin
    /// is conservative-safe as-is; a dedicated re-settle surface (mark the pending
    /// root durable WITHOUT re-driving the mutation) is a roadmap gap
    /// (docs/DEFERRED.md) — until then the retained `reserve_refs > 0` protects the
    /// binding.
    #[error(
        "durable trust settle failed for root {root} AFTER the mutation landed \
         (mutation is durable; binding retained via reserve_refs > 0 — do NOT run \
         `hylla trust repair`, it would unbind this written root): {source}"
    )]
    DurableSettleFailed {
        /// The trusted root whose durable-pin promotion failed.
        root: String,
        /// The underlying settle driver failure.
        #[source]
        source: hylla_settings::SettingsError,
    },
    /// D7/D8 (DL-82(5) full equality): a bound GDD write presented a shadow/session
    /// identity that does NOT match the one already pinned to the target working
    /// band's registry row — a rival session clobbering another's band (the DL-84
    /// S2 cross-shadow-session clobber). Refused BEFORE any disk/graph mutation.
    /// Names BOTH the pinned and the presenting identity so the caller sees which
    /// session owns the band. A band's FIRST write binds its identity and proceeds;
    /// only a later divergent-identity write reaches this variant.
    #[error(
        "gdd-session-identity mismatch on {a:?}@{b} band {band}: bound to \
         session={bs:?}/shadow={bsh:?}, presented session={ps:?}/shadow={psh:?}",
        a = .0.artifact, b = .0.branch, band = .0.band,
        bs = .0.bound_session, bsh = .0.bound_shadow,
        ps = .0.presented_session, psh = .0.presented_shadow
    )]
    SessionIdentityMismatch(Box<SessionIdentityMismatch>),
    /// A session must never guess or replace its committed base.
    #[error(
        "GDD session has no proven exact committed base; run the next full ingest or commit before starting a new session"
    )]
    MissingSessionBase,
    /// An explicit base change cannot overwrite the durable pin.
    #[error(
        "GDD session base conflict: pinned {base:?}, requested {requested:?}; finish with commit or abandon before starting a new session"
    )]
    SessionBaseConflict { base: Snapshot, requested: Snapshot },
    /// Adoption is conditional on the owner observed before the claim.
    #[error("GDD session owner changed during resume; read the session again and retry resume")]
    StaleSessionAdoption,
    /// CRASH-RECOVERY SESSION gate (HYLLA.md universal crash-recovery): the FIRST
    /// mutating edit this freshly-booted process issued against `artifact`@`branch`
    /// found a PRE-EXISTING working band it never opened THIS lifetime — the
    /// stranded band a crashed prior session left, which a restart must NOT
    /// silently continue. Refused BEFORE any disk/graph mutation, carrying the
    /// band + stranded-row volume + the highest consumed seq, and BOTH remedies:
    /// `hylla_gdd_resume` (adopt the band; the next edit lands at `max_seq + 1`) or
    /// `hylla_gdd_abandon` (discard it, restoring committed HEAD). Never a silent
    /// adoption.
    #[error(
        "stale GDD working band on {artifact}@{branch}: band {band} holds {rows} \
         stranded working row(s) (max seq {max_seq}) from a prior session this \
         process did not open — resume (hylla_gdd_resume) or abandon \
         (hylla_gdd_abandon) it before editing"
    )]
    StaleWorkingBand {
        /// The artifact whose stranded working band blocked the edit.
        artifact: String,
        /// The branch half of the band-scope key.
        branch: String,
        /// The stranded working band index `N`.
        band: i64,
        /// Working rows the band holds (nodes + edges, open + closed residue).
        rows: u64,
        /// The highest working sub-sequence consumed — a resume mints at `+1`.
        max_seq: i64,
    },
    /// `hylla_gdd_resume` found NO working band to resume for `artifact`@`branch` —
    /// a fail-loud reject (nothing to adopt), never a silent no-op that would leave
    /// the caller believing a crashed session was recovered. A fresh session simply
    /// edits directly; resume is only for a stranded band.
    #[error("no GDD working band to resume on {artifact}@{branch}")]
    NoWorkingBand {
        /// The artifact the resume targeted.
        artifact: String,
        /// The branch half of the band-scope key.
        branch: String,
    },
    /// `hylla_gdd_resume` found a stranded working band `band` that sits BEHIND
    /// the artifact's committed head band `head_band` (a commit/re-ingest already
    /// promoted the artifact past it — e.g. a mode-2-only crash whose clean git
    /// tree passed the dirty gate). Resume CANNOT coherently continue it: the next
    /// edit mints `working(head_band, seq)` (NOT `band` — a working seq anchors on
    /// the CURRENT committed band), so adopting `band` would misreport `next_seq`,
    /// self-refuse on the second edit (the guard then probes `head_band`), AND
    /// orphan the band-`band` rows below the head. Fail LOUD to `hylla_gdd_abandon`
    /// (discard the orphan, restoring committed head) — never a silent misreport.
    /// Ingest refuses on the orphan too and never sweeps it (SPEC INV-077).
    #[error(
        "stranded GDD working band {band} on {artifact}@{branch} sits BEHIND committed \
         head band {head_band} ({rows} orphaned row(s)) — resume cannot continue a band \
         the artifact has committed past; abandon (hylla_gdd_abandon) it"
    )]
    StrandedBandBehindHead {
        /// The artifact whose stranded band is behind head.
        artifact: String,
        /// The branch half of the band-scope key.
        branch: String,
        /// The stranded working band index `N`, below head.
        band: i64,
        /// The artifact's current committed head band (`> band`).
        head_band: i64,
        /// Orphaned working rows the stranded band holds.
        rows: u64,
    },
}

/// Payload for [`GddToolError::SessionIdentityMismatch`] — `Box`ed in the variant
/// to keep [`GddToolError`] under the `result_large_err` budget (mirroring
/// [`WorkingEdgeConflict`]'s boxing). Names BOTH the identity pinned to the
/// contested band and the one the refused write presented, so the caller sees
/// exactly which session owns the band it collided with.
#[derive(Debug)]
pub(crate) struct SessionIdentityMismatch {
    /// The artifact whose working band is contested.
    pub artifact: String,
    /// The branch half of the band-scope key.
    pub branch: String,
    /// The working band the rival write targeted.
    pub band: i64,
    /// The `session_id` currently pinned to the band.
    pub bound_session: Option<String>,
    /// The `shadow_id` currently pinned to the band.
    pub bound_shadow: Option<String>,
    /// The `session_id` the refused write presented.
    pub presented_session: Option<String>,
    /// The `shadow_id` the refused write presented.
    pub presented_shadow: Option<String>,
}

impl GddToolError {
    /// TRUE iff this failure occurred AFTER a git commit already LANDED (HEAD
    /// advanced, repo mutated) — i.e. the git write is durable and only a
    /// following storage step failed. The TOFU reservation-settle
    /// (`settle_reservations`) consults this to KEEP the trusted-root
    /// binding on such failures (F3): the artifact demonstrably wrote to the root,
    /// so unbinding it would let a rival claim the root and build on our orphan
    /// commit. Currently the sole post-git-write variant is
    /// [`GddToolError::PromoteAfterCommit`]; the graph-only / net-no-op / reused-HEAD
    /// promote faults propagate as plain `Session`/`Storage`-wrapped errors BEFORE
    /// any git commit (never this variant), so they correctly still release.
    fn landed_git_write(&self) -> bool {
        matches!(self, GddToolError::PromoteAfterCommit { .. })
    }
}

impl From<CoordinatorError> for GddToolError {
    /// Pulls the region_hash-conflict case out to its own variant (matching
    /// `hylla_gdd::CoordinatorError`'s own split) and flattens every other
    /// bage/session failure into [`GddToolError::Session`].
    fn from(err: CoordinatorError) -> Self {
        match err {
            CoordinatorError::RegionConflict { path, reason } => {
                GddToolError::RegionConflict { path, reason }
            }
            CoordinatorError::Drift { path } => GddToolError::Drift { path },
            CoordinatorError::Exists { path } => GddToolError::Exists { path },
            CoordinatorError::NotFound { path } => GddToolError::NotFound { path },
            CoordinatorError::NeverIngested { path } => GddToolError::EnvPath { path },
            ref e @ CoordinatorError::LandedWalNotCleared { ref path, .. } => {
                GddToolError::PostEditWalDangling {
                    path: path.clone(),
                    reason: e.to_string(),
                }
            }
            other @ (CoordinatorError::Resolve(_)
            | CoordinatorError::Session(_)
            | CoordinatorError::LeftBehind { .. }
            | CoordinatorError::RecoverLeftPaths { .. }
            | CoordinatorError::PostEditRead { .. }
            | CoordinatorError::PostEditDrift { .. }
            | CoordinatorError::WalHome(_)) => GddToolError::Session(other.to_string()),
        }
    }
}

/// F3 (sol r2): TRUE iff a bage `apply_edit` outcome represents a DURABLE on-disk
/// mutation — it SUCCEEDED (`Ok`: bytes written + read-back verified), or it failed
/// AFTER the commit already wrote the file: the two read-back variants observe the
/// POST-write bytes, [`CoordinatorError::LandedWalNotCleared`] is the WAL clear
/// failing past the write, and a [`CoordinatorError::LeftBehind`] whose residue
/// names a PATH may still hold this edit's bytes. Every remaining reject leaves
/// the disk as found → FALSE. The reserve-settle consults this to RETAIN the
/// trusted-root pin on ANY post-mutation edit failure (never release a root the
/// artifact demonstrably wrote under to a rival).
///
/// Matched EXHAUSTIVELY with no wildcard: a new `CoordinatorError` variant must
/// fail to COMPILE here rather than default into the arm that tells the settle
/// nothing was written.
fn applied_landed_disk(applied: &Result<AppliedEdit, CoordinatorError>) -> bool {
    let Err(err) = applied else { return true };
    match err {
        CoordinatorError::PostEditRead { .. }
        | CoordinatorError::PostEditDrift { .. }
        | CoordinatorError::LandedWalNotCleared { .. } => true,
        CoordinatorError::LeftBehind { residue, .. } => residue.iter().any(|r| match r {
            Residue::NotUndone { .. } | Residue::ChangedSince { .. } => true,
            Residue::IntentNotCleared { .. } => false,
        }),
        CoordinatorError::Resolve(_)
        | CoordinatorError::RecoverLeftPaths { .. }
        | CoordinatorError::WalHome(_)
        | CoordinatorError::RegionConflict { .. }
        | CoordinatorError::Drift { .. }
        | CoordinatorError::Exists { .. }
        | CoordinatorError::NotFound { .. }
        | CoordinatorError::NeverIngested { .. }
        | CoordinatorError::Session(_) => false,
    }
}

impl From<GddToolError> for rmcp::ErrorData {
    fn from(err: GddToolError) -> Self {
        match err {
            // Delegate to McpError's own mapping so `out-of-scope-write`
            // keeps its canonical JSON-RPC shape/tag everywhere in this
            // crate, not just here.
            GddToolError::Scope(e) => e.into(),
            e @ GddToolError::PublicationPosition(_) => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({ "hylla_error": "invalid_publication_position" })),
            ),
            // D4c: a caller-fault authority violation (wrong artifact for a
            // trusted root) → `invalid_params` with a stable machine tag, NOT
            // `internal_error` — mirrors the `trust_required` contract so a
            // bound client branches on the tag, never the message.
            e @ GddToolError::TrustBindingMismatch { .. } => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({ "hylla_error": "trust_binding_mismatch" })),
            ),
            // D5b caller-fault rejects → `invalid_params` with stable machine
            // tags so a bound client branches on the tag, never the message.
            e @ GddToolError::DirtyTree { .. } => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({ "hylla_error": "dirty_tree" })),
            ),
            e @ GddToolError::NothingToCommit { .. } => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({ "hylla_error": "nothing_to_commit" })),
            ),
            e @ GddToolError::CommitIdentityUnset => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({ "hylla_error": "commit_identity_unset" })),
            ),
            e @ GddToolError::EmptyCommitMessage => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({ "hylla_error": "empty_commit_message" })),
            ),
            e @ GddToolError::GitBranchMismatch { .. } => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({ "hylla_error": "git_branch_mismatch" })),
            ),
            e @ GddToolError::NoOpSession { .. } => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({ "hylla_error": "no_op_session" })),
            ),
            e @ GddToolError::UnmappedGitHead { .. } => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({ "hylla_error": "unmapped_git_head" })),
            ),
            e @ GddToolError::PathNotRootRelative { .. } => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({ "hylla_error": "path_not_root_relative" })),
            ),
            e @ GddToolError::PathEscapesArtifactRoot { .. } => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({ "hylla_error": "path_escapes_artifact_root" })),
            ),
            e @ GddToolError::EnvPath { .. } => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({ "hylla_error": "env_path_refused" })),
            ),
            e @ GddToolError::MissingSessionBase => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({ "hylla_error": "gdd_session_missing_base" })),
            ),
            e @ GddToolError::SessionBaseConflict { .. } => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({ "hylla_error": "gdd_session_base_conflict" })),
            ),
            e @ GddToolError::StaleSessionAdoption => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({ "hylla_error": "gdd_session_adoption_stale" })),
            ),
            // D7/D8 caller-fault (a rival session's write) → `invalid_params` with a
            // stable machine tag, mirroring the trust-binding-mismatch contract.
            e @ GddToolError::SessionIdentityMismatch(_) => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({ "hylla_error": "gdd_session_identity_mismatch" })),
            ),
            // Crash-recovery caller-fault → `invalid_params` with a stable machine
            // tag AND the structured band/rows/max_seq + remedies, so a bound
            // client drives resume|abandon off the payload, never a string-parse.
            ref e @ GddToolError::StaleWorkingBand {
                band,
                rows,
                max_seq,
                ..
            } => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({
                    "hylla_error": "stale_working_band",
                    "band": band,
                    "rows": rows,
                    "max_seq": max_seq,
                    "remedies": ["hylla_gdd_resume", "hylla_gdd_abandon"],
                })),
            ),
            e @ GddToolError::NoWorkingBand { .. } => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({ "hylla_error": "no_working_band" })),
            ),
            // Stranded-band-behind-head caller-fault → `invalid_params` with a
            // stable tag + the structured bands/rows + the single coherent remedy
            // (abandon), so a bound client drives recovery off the payload rather
            // than a string-parse. Resume is NOT a valid remedy here (the band is
            // orphaned below head), so only `hylla_gdd_abandon` is offered.
            ref e @ GddToolError::StrandedBandBehindHead {
                band,
                head_band,
                rows,
                ..
            } => rmcp::ErrorData::invalid_params(
                e.to_string(),
                Some(serde_json::json!({
                    "hylla_error": "stranded_band_behind_head",
                    "band": band,
                    "head_band": head_band,
                    "rows": rows,
                    "remedies": ["hylla_gdd_abandon"],
                })),
            ),
            // F11 (sol MAJOR): the git commit LANDED but its promote failed — an
            // orphan commit now exists whose recovery is an IDEMPOTENT retry with
            // the SAME hash. That recovery is machine-driven, so the wire error
            // MUST carry a stable `hylla_error` tag AND the structured `commit`
            // hash — never force a client to string-parse the human message off a
            // bare `internal_error`. Stays `internal_error` (a genuine server-side
            // fault, not caller-fault `invalid_params`), but now with a recovery
            // payload. The Display string still names the hash for logs.
            // The file write LANDED with no graph fold: machine-driven recovery
            // must reconcile durable bytes, so the path travels as a structured
            // field rather than making a client string-parse a session error.
            ref e @ GddToolError::PostEditWalDangling { ref path, .. } => {
                rmcp::ErrorData::internal_error(
                    e.to_string(),
                    Some(serde_json::json!({
                        "hylla_error": "post_edit_wal_dangling",
                        "path": path,
                    })),
                )
            }
            ref e @ GddToolError::PromoteAfterCommit { ref commit, .. } => {
                rmcp::ErrorData::internal_error(
                    e.to_string(),
                    Some(serde_json::json!({
                        "hylla_error": "promote_after_commit",
                        "commit": commit,
                    })),
                )
            }
            // sol r3 finding 4: the mutation LANDED but the durable-pin promotion
            // failed. Machine-flagged `mutation_landed` so a client never re-drives
            // the write believing it was rejected — the pin is retained
            // (`reserve_refs > 0`, rivals locked out). Recovery is a roadmap
            // re-settle surface, NOT `hylla trust repair` (finding 7: repair would
            // unbind this durably-written root); see `DurableSettleFailed` doc.
            ref e @ GddToolError::DurableSettleFailed { ref root, .. } => {
                rmcp::ErrorData::internal_error(
                    e.to_string(),
                    Some(serde_json::json!({
                        "hylla_error": "durable_settle_failed",
                        "mutation_landed": true,
                        "root": root,
                    })),
                )
            }
            other => rmcp::ErrorData::internal_error(other.to_string(), None),
        }
    }
}

/// The file-leg operation `hylla_graph_edit` performs, tagged by `leg` on
/// the wire (`#[serde(tag = "leg")]`) so a client selects exactly one shape
/// per call.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(tag = "leg", rename_all = "snake_case")]
pub enum GraphEditLeg {
    /// Region-anchored edit of an existing byte-addressable node, driven
    /// through `Coordinator::apply_edit` (region_hash OCC, file-first
    /// two-phase prepare/commit).
    EditRegion {
        /// The node whose current locator anchors the edit.
        node_id: String,
        /// The replacement text for that node's span.
        new_text: String,
    },
    /// Whole-file create: lands a new file through the Coordinator and mints
    /// one whole-file graph node for it.
    CreateFile {
        /// The path to create, relative to the artifact root. Absolute paths,
        /// `..`, `.` and anything resolving outside the root are refused.
        path: String,
        /// The full content of the new file.
        content: String,
    },
    /// Whole-file delete: drift-gated unlink; closes the version window of
    /// every open node under `path`.
    DeleteFile {
        /// The path to delete, relative to the artifact root.
        path: String,
        /// The raw_hash the live bytes must still match.
        expected_raw_hash: String,
    },
    /// Whole-file move: drift-gated relocate; closes the source path's open
    /// nodes and mints a whole-file node at the destination.
    MoveFile {
        /// The source path, relative to the artifact root.
        from: String,
        /// The destination path, relative to the artifact root.
        to: String,
        /// The raw_hash the live source bytes must still match.
        expected_raw_hash: String,
    },
}

#[cfg(test)]
impl GraphEditLeg {
    /// The fieldless [`GraphEditLegTag`] of this leg — a NO-WILDCARD bridge (S5):
    /// a new [`GraphEditLeg`] variant fails to compile until it is tagged here, so
    /// it cannot be added without landing in [`GraphEditLegTag::ALL`] the
    /// authority-gate matrix drives.
    pub(crate) fn tag(&self) -> GraphEditLegTag {
        match self {
            GraphEditLeg::EditRegion { .. } => GraphEditLegTag::EditRegion,
            GraphEditLeg::CreateFile { .. } => GraphEditLegTag::CreateFile,
            GraphEditLeg::DeleteFile { .. } => GraphEditLegTag::DeleteFile,
            GraphEditLeg::MoveFile { .. } => GraphEditLegTag::MoveFile,
        }
    }
}

/// Wire params for `hylla_graph_edit`.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GraphEditParams {
    /// The artifact the edit targets. New working rows require a proven exact
    /// committed base; if absent, run the next full ingest or commit first.
    pub artifact_id: String,
    /// The artifact's branch.
    pub branch: String,
    /// Which leg to run and its operands.
    #[serde(flatten)]
    pub leg: GraphEditLeg,
}

/// `hylla_graph_edit` output for a landed edit.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GraphEditOutput {
    /// The node that was edited.
    pub node_id: String,
    /// The file the edit landed in, IN THE SAME TERMS AS `node_id`: relative to
    /// the artifact root, the string the graph holds, never a directory on this
    /// machine. Every leg answers the same way, so a caller has one name per file.
    pub path: String,
    /// Inclusive starting byte offset of the changed range.
    pub changed_start: u64,
    /// Exclusive ending byte offset of the changed range.
    pub changed_end: u64,
    /// The region_hash of the post-edit region bytes.
    pub new_region_hash: String,
}

/// Provenance string every mode-2 agent-minted edge carries: agent-curated, NOT
/// `human-curated` (which is the confidence-`1.0` ceiling), so a downstream
/// rerank/filter can tell a graph-edit mint from a structural extraction.
const MODE2_EDGE_PROVENANCE: &str = "mcp.graph_edit@0";

/// Shared scope selector for the four mode-2 legs (DL-70 r5). `corpus == true`
/// rides the U2 corpus SENTINEL [`ArtifactRef`] (`artifact_id`/`branch` MUST be
/// absent — a supplied one is a LOUD [`GddToolError::CorpusScopeConflict`], never
/// silent precedence); otherwise BOTH `artifact_id` and `branch` are required.
/// ALWAYS returns [`Scope::Artifact`] — a literal [`Scope::Corpus`] never reaches
/// the working band (advance.rs `require_artifact_scope`), so corpus metadata is
/// addressed through the sentinel artifact, single-sourced via
/// [`corpus_concept_namespace`].
fn resolve_meta_scope(
    corpus: bool,
    artifact_id: Option<&str>,
    branch: Option<&str>,
) -> Result<(ArtifactRef, Scope), GddToolError> {
    let artifact = if corpus {
        if artifact_id.is_some() || branch.is_some() {
            return Err(GddToolError::CorpusScopeConflict);
        }
        corpus_concept_namespace()
    } else {
        let id = artifact_id.ok_or(GddToolError::MissingArtifactScope)?;
        let br = branch.ok_or(GddToolError::MissingArtifactScope)?;
        ArtifactRef::new(id, br)?
    };
    let scope = Scope::Artifact(artifact.clone());
    Ok((artifact, scope))
}

/// Parses a mode-2 `confidence_tier` wire token, defaulting `None` to
/// [`ConfidenceTier::Inferred`] (an agent-minted edge is a heuristic judgment,
/// not a tree-sitter extraction). An unknown token fails LOUD.
fn parse_confidence_tier(token: Option<&str>) -> Result<ConfidenceTier, GddToolError> {
    match token {
        None => Ok(ConfidenceTier::Inferred),
        Some("EXTRACTED") => Ok(ConfidenceTier::Extracted),
        Some("INFERRED") => Ok(ConfidenceTier::Inferred),
        Some("AMBIGUOUS") => Ok(ConfidenceTier::Ambiguous),
        Some(other) => Err(GddToolError::UnknownConfidenceTier {
            token: other.to_string(),
        }),
    }
}

/// Wire params for `hylla_graph_edit_add_node` (mode-2 graph-only node mint).
/// `repo_path` is a REQUIRED trust anchor on every mode-2 leg (§0/DL-1): a
/// path-less mode-2 mint still gates on an explicit trusted repo, keeping the
/// path-keyed trust store fail-closed and branch-free.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GraphEditAddNodeParams {
    /// The trusted repo this metadata edit belongs to (trust anchor).
    pub repo_path: String,
    /// Ride the corpus sentinel scope instead of an artifact (DL-70 r5).
    #[serde(default)]
    pub corpus: bool,
    /// The target artifact id (required unless `corpus`).
    pub artifact_id: Option<String>,
    /// The target branch (required unless `corpus`).
    pub branch: Option<String>,
    /// The node-id segment under the resolved artifact.
    pub segment: String,
    /// The node's structural kind (scope-gated).
    pub kind: String,
    /// The node's display name.
    pub name: String,
    /// Optional raw content for the graph-only node.
    pub content: Option<String>,
}

/// Wire params for `hylla_graph_edit_add_edge` (mode-2 graph-only edge mint).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GraphEditAddEdgeParams {
    /// The trusted repo this metadata edit belongs to (trust anchor).
    pub repo_path: String,
    /// Ride the corpus sentinel scope instead of an artifact (DL-70 r5).
    #[serde(default)]
    pub corpus: bool,
    /// The target artifact id (required unless `corpus`).
    pub artifact_id: Option<String>,
    /// The target branch (required unless `corpus`).
    pub branch: Option<String>,
    /// Source endpoint node id (must exist).
    pub from: String,
    /// Target endpoint node id (must exist).
    pub to: String,
    /// Structural family token (`contains`/`depends_on`/`defines_value_of`).
    pub edge_family: String,
    /// Dependency verb — required iff `edge_family == depends_on`.
    pub relation_kind: Option<String>,
    /// Confidence in `[0.0, 1.0]`.
    pub confidence: f32,
    /// Trust bucket token (`EXTRACTED`/`INFERRED`/`AMBIGUOUS`); default
    /// `INFERRED`.
    pub confidence_tier: Option<String>,
}

/// Wire params for `hylla_graph_edit_remove_edge` (mode-2 working-edge close).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GraphEditRemoveEdgeParams {
    /// The trusted repo this metadata edit belongs to (trust anchor).
    pub repo_path: String,
    /// Ride the corpus sentinel scope instead of an artifact (DL-70 r5).
    #[serde(default)]
    pub corpus: bool,
    /// The target artifact id (required unless `corpus`).
    pub artifact_id: Option<String>,
    /// The target branch (required unless `corpus`).
    pub branch: Option<String>,
    /// Source endpoint node id.
    pub from: String,
    /// Target endpoint node id.
    pub to: String,
    /// Structural family token of the edge to close.
    pub edge_family: String,
    /// Dependency verb refining the identity (`None` off `depends_on`).
    pub relation_kind: Option<String>,
}

/// Wire params for `hylla_graph_edit_update_metadata` (mode-2 in-place advance).
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GraphEditUpdateMetadataParams {
    /// The trusted repo this metadata edit belongs to (trust anchor).
    pub repo_path: String,
    /// Ride the corpus sentinel scope instead of an artifact (DL-70 r5).
    #[serde(default)]
    pub corpus: bool,
    /// The target artifact id (required unless `corpus`).
    pub artifact_id: Option<String>,
    /// The target branch (required unless `corpus`).
    pub branch: Option<String>,
    /// The node id to update.
    pub node_id: String,
    /// New display name (at least one of name/content required).
    pub name: Option<String>,
    /// New content (at least one of name/content required).
    pub content: Option<String>,
}

/// `hylla_graph_edit_add_node`/`_update_metadata` output — a path-less mode-2
/// node op (never [`GraphEditOutput`], which is file-centric).
#[derive(Debug, Serialize, JsonSchema)]
pub struct GraphEditMetaOutput {
    /// The minted/updated node id.
    pub node_id: String,
    /// The packed working snapshot the op landed at.
    pub snapshot: i64,
}

/// `hylla_graph_edit_add_edge`/`_remove_edge` output.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GraphEditEdgeOutput {
    /// Source endpoint node id.
    pub from: String,
    /// Target endpoint node id.
    pub to: String,
    /// Structural family token.
    pub edge_family: String,
    /// Dependency verb (`None` off `depends_on`).
    pub relation_kind: Option<String>,
    /// The packed working snapshot the op landed/closed at.
    pub snapshot: i64,
}

/// Caller-resolved publication clocks; gitless scopes must explicitly supply null.
pub use super::publication_position::{
    PublicationPosition as GddPublicationPosition, ReleaseScheme as GddReleaseScheme,
};

/// Wire params for `hylla_gdd_commit` (D5b): the GDD-session commit + promote.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GddCommitParams {
    /// Required publication coordinates; omission is a wire validation error.
    pub publication_position: GddPublicationPosition,
    /// The trusted git worktree the session edited (trust anchor + commit root).
    pub repo_path: String,
    /// The artifact whose working band is being committed.
    pub artifact_id: String,
    /// The artifact's branch.
    pub branch: String,
    /// The commit message stamped on the promoted commit.
    pub message: String,
    /// Allow committing while OTHER (non-session) paths are dirty in the tree.
    /// Even when set, ONLY the session-touched paths are staged (anti-laundering
    /// — the dirty non-session paths are never committed), DL-82 ruling 4.
    #[serde(default)]
    pub allow_dirty: bool,
}

/// Wire params for `hylla_gdd_resume`: adopt a crashed session's stranded working
/// band. NO repo/trust-path arg — resume touches no disk, only session state.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GddResumeParams {
    /// The artifact whose stranded working band is being resumed. Resume retains
    /// its durable exact committed base; it never clears or reconstructs it.
    pub artifact_id: String,
    /// The artifact's branch.
    pub branch: String,
}

/// `hylla_gdd_resume` output — the adopted band's state (NO SILENT CAPS: the exact
/// stranded volume + where the next edit lands), so the caller resumes editing
/// with full knowledge of what it inherited.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GddResumeOutput {
    /// The adopted working band index `N`.
    pub band: i64,
    /// Highest working sub-sequence the stranded band already consumed.
    pub max_seq: i64,
    /// Where a SAME-IDENTITY continuation edit lands (`max_seq + 1`,
    /// StaleSeq-CAS-enforced). NOT a band-wide reservation: a resumed session that
    /// opens a NEW identity (create / move destination) mints that identity's own
    /// `working(band, 1)` instead — this reports the max-seq identity's next seq,
    /// the shape a client continuing the pre-crash node drives off (sol F9).
    pub next_seq: i64,
    /// Working rows inherited (nodes + edges, open edits + closed residue).
    pub rows: u64,
    /// Always false: resume preserves the durable exact base and adopts its
    /// captured owner generation atomically. Commit and abandon clear the pin.
    pub registry_cleared: bool,
}

/// Wire params for `hylla_gdd_abandon` (D7/D8): the explicit GDD-session discard.
#[derive(Debug, Deserialize, JsonSchema)]
pub struct GddAbandonParams {
    /// The trusted git worktree the session edited (trust anchor + restore root).
    pub repo_path: String,
    /// The artifact whose working band is being discarded.
    pub artifact_id: String,
    /// The artifact's branch.
    pub branch: String,
    /// Restore session-touched paths EVEN IF a path's live bytes drifted from the
    /// working-band hash (an external/harness edit after the GDD edit). Default
    /// `false` fails LOUD on drift ([`GddToolError::Drift`]) — no silent discard of
    /// an external edit; `true` is the explicit "I know, restore to HEAD anyway".
    #[serde(default)]
    pub force: bool,
}

/// `hylla_gdd_abandon` output — the storage [`hylla_storage::AbandonReport`]
/// counts surfaced VERBATIM (NO SILENT CAPS, SPEC §1.1.22) PLUS the file-side
/// restore result. The restore ran BEFORE the graph abandon (ordering: a restore
/// failure must not strand a wiped band — a restored-files-but-band-alive state is
/// resumable, the inverse is not), so a populated `restored_paths` with these
/// counts means BOTH legs completed.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GddAbandonOutput {
    /// Repo-relative session paths restored to their committed-HEAD bytes (or
    /// DELETED, for a session-CREATED file absent from HEAD) — the file-side undo,
    /// reported explicitly, never a silent count.
    pub restored_paths: Vec<String>,
    /// Working-band NODE rows deleted (from [`hylla_storage::AbandonReport`]).
    pub nodes_removed: u64,
    /// Working-band EDGE rows deleted (from [`hylla_storage::AbandonReport`]).
    pub edges_removed: u64,
    /// First-edit-closed committed originals RE-OPENED to restore HEAD (from
    /// [`hylla_storage::AbandonReport`]) — auditable, never silent.
    pub committed_rows_reopened: u64,
    /// Identities left CLOSED because conflicting later committed truth exists
    /// (from [`hylla_storage::AbandonReport::reopen_anomalies`]) — a fail-loud
    /// surface, never a silent skip.
    pub reopen_anomalies: Vec<String>,
    /// TRUE iff a session-registry pin (D7/D8) existed for the discarded band and
    /// was cleared, freeing it for the next session to rebind.
    pub registry_cleared: bool,
}

impl GddAbandonOutput {
    /// Builds the tool output from the storage abandon report + the file-side
    /// restore set + the registry-clear result. ONE construction site so the
    /// passthrough stays field-complete.
    fn from_report(
        restored_paths: Vec<String>,
        report: &hylla_storage::AbandonReport,
        registry_cleared: bool,
    ) -> Self {
        Self {
            restored_paths,
            nodes_removed: report.nodes_removed,
            edges_removed: report.edges_removed,
            committed_rows_reopened: report.committed_rows_reopened,
            reopen_anomalies: report.reopen_anomalies.clone(),
            registry_cleared,
        }
    }
}

/// `hylla_gdd_commit` output — the git commit hash + the storage
/// [`hylla_storage::PromoteReport`] surfaced VERBATIM (NO SILENT CAPS,
/// SPEC §1.1.22): every promote count the caller may need is passed through.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GddCommitOutput {
    /// The landed (or, on an idempotent retry, reused) git commit hash, or
    /// `None` for a D5c GRAPH-ONLY promote: a mode-2-only session (add_node /
    /// add_edge / remove_edge / update_metadata — no file legs) has nothing
    /// file-backed to commit, so no git hash is minted and the `snapshot_versions`
    /// row records `git_hash = None`. Fail-loud CLEAN — `None` is the explicit
    /// graph-only signal, NEVER an empty-string sentinel.
    pub commit: Option<String>,
    /// The committed band `N+1` the working band promoted to — the version
    /// ORDINAL the hash maps to in the write-once `snapshot_versions` table.
    pub ordinal: i64,
    /// The packed committed snapshot value (`committed(N+1)` i64) the mapping
    /// was recorded at.
    pub committed_snapshot: i64,
    /// OPEN working rows re-stamped to committed (from `PromoteReport`).
    pub rows_promoted: u64,
    /// CLOSED working residue deleted (from `PromoteReport`).
    pub residue_deleted: u64,
    /// Pre-session closes re-stamped forward to the committed boundary (from
    /// `PromoteReport`) — auditable, never silent (DL-71 ruling 3).
    pub restamped_closes: u64,
    /// OTHER live working bands co-resident at commit time (from
    /// `PromoteReport`) — a loud multi-session signal, never silently swept.
    pub other_working_bands: Vec<i64>,
}

impl GddCommitOutput {
    /// Builds the tool output from a promote report + the optional commit hash
    /// (`Some` = file-backed commit, `None` = D5c graph-only promote). ONE
    /// construction site so the two promote paths stay field-identical — a new
    /// `PromoteReport` passthrough field can never be wired on one path only.
    fn from_report(commit: Option<String>, report: &hylla_storage::PromoteReport) -> Self {
        Self {
            commit,
            ordinal: report.committed_snapshot.band(),
            committed_snapshot: report.committed_snapshot.value(),
            rows_promoted: report.rows_promoted,
            residue_deleted: report.residue_deleted,
            restamped_closes: report.restamped_closes,
            other_working_bands: report.other_working_bands.clone(),
        }
    }
}

/// Wire params for `hylla_gdd_read`: the node whose live bytes the caller is
/// about to edit. Node-addressed, never path-addressed — the edit legs anchor on
/// a node, so a read that anchored on anything else could not feed them.
#[derive(Debug, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GddReadParams {
    /// The artifact the read is pinned to (authority identity key).
    pub artifact_id: String,
    /// The artifact's branch (authority identity key).
    pub branch: String,
    /// The node to read: a located node yields its REGION, a locator-less
    /// whole-file node its full source.
    pub node_id: String,
}

/// `hylla_gdd_read` output. The span fields are `None` for a whole-file read of a
/// locator-less node — the shape that node actually carries, never a synthesized
/// `0..len` that would look like a region anchor an edit could CAS against.
#[derive(Debug, Serialize, JsonSchema)]
pub struct GddReadOutput {
    /// The node read.
    pub node_id: String,
    /// The node's structural kind.
    pub kind: String,
    /// The file the bytes came from, IN THE SAME TERMS AS `node_id` — the path
    /// the graph holds, which is relative to the artifact root (DL-348 item 4).
    /// Answering the on-disk path instead would hand an agent the checkout root
    /// this machine happens to use, and a string `edit_region` does not accept.
    /// `None` for a whole-file read served from the node's own stored source.
    pub path: Option<String>,
    /// Start of the returned span, 0-based UTF-8 byte offset.
    pub start_byte: Option<u64>,
    /// End of the returned span, exclusive.
    pub end_byte: Option<u64>,
    /// The region anchor a follow-up `edit_region` will CAS against, so a caller
    /// can tell its read went stale before it spends an edit.
    pub region_hash: Option<String>,
    /// The text read.
    pub text: String,
}

#[tool_router(router = gdd_tool_router, vis = "pub(crate)")]
impl HyllaServer {
    /// Runs one file-leg GDD edit op (SPEC §6.7.5/§6.7.6).
    #[tool(
        name = "hylla_graph_edit",
        description = "File-first GDD edit leg: edit_region lands a region-anchored edit; create_file/delete_file/move_file drive bage's whole-file lifecycle ops. Every path is relative to the artifact root; absolute paths and escapes are refused. Every leg reflects its change in the graph in the same call. After the trust gate, edit_region and create_file/move_file DESTINATION refuse (lsp-unavailable) on CODE-language targets with no configured LSP; doc-class files (.txt/LICENSE/.env/Dockerfile/Cargo.lock/.md) proceed in bage whole-file/markdown mode, and delete_file/move_file SOURCE are unaffected."
    )]
    async fn hylla_graph_edit_tool(
        &self,
        Parameters(params): Parameters<GraphEditParams>,
    ) -> Result<Json<GraphEditOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_graph_edit")?;
        self.run_graph_edit(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Mode-2 graph-only node mint: opens a working-band node with NO file leg
    /// (shadow metadata), so it is VISIBLE at HEAD yet uncommitted until
    /// `hylla_gdd_commit` (SPEC §1.1.3, DL-9). `locator` is always absent.
    #[tool(
        name = "hylla_graph_edit_add_node",
        description = "Mode-2 metadata: mints a working-band node (graph-only, no file leg). locator is always absent; opens at working(head_band, seq), uncommitted until hylla_gdd_commit."
    )]
    async fn hylla_graph_edit_add_node_tool(
        &self,
        Parameters(params): Parameters<GraphEditAddNodeParams>,
    ) -> Result<Json<GraphEditMetaOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_graph_edit_add_node")?;
        self.run_add_node(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Mode-2 graph-only edge mint: opens a working-band edge between two
    /// EXISTING nodes (endpoints fail-loud if absent), MINT-ONLY (D3s-1a) —
    /// uncommitted until `hylla_gdd_commit`.
    #[tool(
        name = "hylla_graph_edit_add_edge",
        description = "Mode-2 metadata: mints a working-band edge between two existing nodes in ONE resolved scope (graph-only; cross-scope shapes mint via concept submit). Endpoints must exist. Opens at working(head_band, seq), uncommitted until hylla_gdd_commit."
    )]
    async fn hylla_graph_edit_add_edge_tool(
        &self,
        Parameters(params): Parameters<GraphEditAddEdgeParams>,
    ) -> Result<Json<GraphEditEdgeOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_graph_edit_add_edge")?;
        self.run_add_edge(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Mode-2 graph-only edge removal: closes a working edge row staged THIS
    /// session. Committed-edge removal is out of scope this MVP phase (mint-only
    /// lifecycle) — it lands with promote/reconcile and hard-rejects here.
    #[tool(
        name = "hylla_graph_edit_remove_edge",
        description = "Mode-2 metadata: closes an edge staged this session (working-band). Committed-edge removal is not supported this phase (mint-only lifecycle); it lands with promote/reconcile."
    )]
    async fn hylla_graph_edit_remove_edge_tool(
        &self,
        Parameters(params): Parameters<GraphEditRemoveEdgeParams>,
    ) -> Result<Json<GraphEditEdgeOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_graph_edit_remove_edge")?;
        self.run_remove_edge(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Mode-2 graph-only metadata update: in-place working-band advance of an
    /// existing node's `name`/`content` under a content-hash CAS (no new
    /// history row, DL-5(c)).
    #[tool(
        name = "hylla_graph_edit_update_metadata",
        description = "Mode-2 metadata: in-place update of a node's name/content (working-band advance, content-hash CAS). At least one of name/content required."
    )]
    async fn hylla_graph_edit_update_metadata_tool(
        &self,
        Parameters(params): Parameters<GraphEditUpdateMetadataParams>,
    ) -> Result<Json<GraphEditMetaOutput>, rmcp::ErrorData> {
        self.scope()
            .check_tool("hylla_graph_edit_update_metadata")?;
        self.run_update_metadata(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// D5b: commits the GDD session's working band as one durable snapshot —
    /// gix-commits the session-touched paths (explicit signature, no gitconfig)
    /// THEN atomically promotes the working band, recording the commit
    /// hash->ordinal mapping. The MVP sole commit surface (HYLLA.md §1: git
    /// commits run THROUGH Hylla).
    #[tool(
        name = "hylla_gdd_commit",
        description = "Commits the GDD session's working band: gix-commits the session-touched paths with an explicit signature (never gitconfig) then atomically promotes the working band to a committed snapshot, recording the commit hash->ordinal mapping. A mode-2-only session (add_node/add_edge/remove_edge/update_metadata, no file legs) promotes graph-only: no git commit is minted and `commit` is null. Rejects a tree dirty outside the session set unless allow_dirty (which still stages only session paths)."
    )]
    async fn hylla_gdd_commit_tool(
        &self,
        Parameters(params): Parameters<GddCommitParams>,
    ) -> Result<Json<GddCommitOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_gdd_commit")?;
        self.run_gdd_commit(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Explicitly ABANDONS a GDD session (D7/D8): restores every session-touched
    /// worktree path to committed HEAD then discards the working band — the
    /// caller-initiated counterpart of `hylla_gdd_commit`.
    #[tool(
        name = "hylla_gdd_abandon",
        description = "Discards a GDD edit session: restores session-touched worktree paths to committed HEAD (session-created files deleted) then deletes the working-band rows, atomically per leg. Graph abandon runs LAST so a restore failure never strands a wiped band. WARNING: this DESTROYS the session's uncommitted edits, and it refuses (drift) when a touched path's live bytes match neither the hash the session recorded for it nor committed HEAD. Pass force:true only to discard that divergence too."
    )]
    async fn hylla_gdd_abandon_tool(
        &self,
        Parameters(params): Parameters<GddAbandonParams>,
    ) -> Result<Json<GddAbandonOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_gdd_abandon")?;
        self.run_gdd_abandon(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// Resumes a crashed GDD session's stranded working band (crash-recovery
    /// resume|abandon) — adopts the band so editing continues at `max_seq + 1`,
    /// promoting the whole band (pre-crash + resumed) at the next commit.
    #[tool(
        name = "hylla_gdd_resume",
        description = "Resumes a crashed GDD edit session: atomically adopts its owner generation and preserves its durable exact committed base, without clearing or rebinding. The next continuation edit lands at max_seq+1 and hylla_gdd_commit later promotes the whole band. Rival identities are refused, including bound versus unbound callers. Missing base refuses before file mutation: run the next full ingest or commit. The RESUME remedy for stale_working_band (the other is hylla_gdd_abandon). Fails loud (no_working_band) if there is nothing to resume."
    )]
    async fn hylla_gdd_resume_tool(
        &self,
        Parameters(params): Parameters<GddResumeParams>,
    ) -> Result<Json<GddResumeOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_gdd_resume")?;
        self.run_gdd_resume(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }

    /// The GDD loop's READ half: the live bytes a `hylla_graph_edit` leg will
    /// anchor on. Without it an agent must fall back to a builtin file tool to
    /// see what it is editing, which defeats HYLLA.md §1's "agents edit through
    /// Hylla's GDD tools" (and the lagom context-minimality that rests on those
    /// builtins being absent).
    #[tool(
        name = "hylla_gdd_read",
        description = "Reads what a GDD edit will target: a located node returns its REGION bytes from the live worktree (with the region_hash a follow-up edit_region CASes against); a locator-less whole-file node returns its full stored source. Trust-gated exactly like the write legs, and pinned to the same artifact/branch/session identity — never a path-addressed read of arbitrary disk."
    )]
    async fn hylla_gdd_read_tool(
        &self,
        Parameters(params): Parameters<GddReadParams>,
    ) -> Result<Json<GddReadOutput>, rmcp::ErrorData> {
        self.scope().check_tool("hylla_gdd_read")?;
        self.run_gdd_read(params)
            .await
            .map(Json)
            .map_err(rmcp::ErrorData::from)
    }
}

impl HyllaServer {
    /// D4b: enforces this spawn's per-lagom AUTHORITY binding on a GDD write
    /// leg BEFORE its trust/scope/CAS gates and BEFORE any disk or graph
    /// mutation. UNBOUND serve → `Ok(None)` (nothing pinned to enforce). A
    /// BOUND serve REFUSES a write whose resolved `call` artifact/branch strays
    /// from the pinned identity ([`McpError::ArtifactOutOfScope`] /
    /// [`McpError::BranchMismatch`]) or that carries no fixed shadow identity to
    /// land in ([`McpError::WriteIdentityRequired`], DL-82 presence-gate) —
    /// LOUD, so a stray write never touches state. `Some(identity)` = the fixed
    /// [`ShadowSessionIdentity`] the leg MAY thread into a future fold/audit
    /// slot; today no output shape carries it (DL-82 presence-gate ONLY), so the
    /// callers discard it after the gate passes. Every gated GDD write leg (the
    /// file + mode-2 legs the S5 matrix iterates) calls this first.
    fn enforce_write_binding(
        &self,
        call: &ArtifactRef,
    ) -> Result<Option<ShadowSessionIdentity>, GddToolError> {
        Ok(enforce_write_authority(
            call,
            self.scope().authority.as_ref(),
        )?)
    }

    /// D7/D8: the AUTHORITY gate ([`Self::enforce_write_binding`]) PLUS the
    /// per-band session-identity registry (DL-82(5) full equality). Every mutating
    /// GDD leg calls this FIRST — the presence-gate alone (pre-D7) let a SECOND
    /// bound identity land rows in a band another session already opened (DL-84 S2
    /// clobber). Here the FIRST write for a band binds its identity; a later write
    /// by a DIFFERENT identity is a fail-loud
    /// [`GddToolError::SessionIdentityMismatch`], never a silent adoption.
    ///
    /// Unbound callers use the same NULL-safe ownership checks as bound callers.
    /// The first claim pins the artifact's exact committed head. Continuations
    /// retain that durable base. No trust store means no registry handle; the
    /// path and base gates still refuse before mutation.
    async fn enforce_write_session(
        &self,
        artifact: &ArtifactRef,
    ) -> Result<SessionPinGuard, GddToolError> {
        let identity = self
            .enforce_write_binding(artifact)?
            .unwrap_or(ShadowSessionIdentity {
                session_id: None,
                shadow_id: None,
            });
        let Some(gate) = self.trust() else {
            return Err(GddToolError::ArtifactRootStoreUnavailable {
                artifact: format!("{}@{}", artifact.artifact_id, artifact.branch),
            });
        };
        let head = match self.storage().get_artifact(artifact).await {
            Ok(meta) => meta.latest_version,
            Err(StorageError::ArtifactNotFound(_)) => return Err(GddToolError::MissingSessionBase),
            Err(error) => return Err(error.into()),
        };
        let band = head.band().max(1);
        // Continuations use the durable exact base, never a reconstruction from
        // the working band or the latest full-ingest producer state.
        let base = match gate.session_get(artifact, band).await? {
            Some(owner) => {
                if owner.session_id != identity.session_id || owner.shadow_id != identity.shadow_id
                {
                    return Err(GddToolError::SessionIdentityMismatch(Box::new(
                        SessionIdentityMismatch {
                            artifact: artifact.artifact_id.to_string(),
                            branch: artifact.branch.to_string(),
                            band,
                            bound_session: owner.session_id,
                            bound_shadow: owner.shadow_id,
                            presented_session: identity.session_id,
                            presented_shadow: identity.shadow_id,
                        },
                    )));
                }
                owner.base.ok_or(GddToolError::MissingSessionBase)?
            }
            None => {
                if self.storage().working_band_state(artifact).await?.is_some() {
                    return Err(GddToolError::MissingSessionBase);
                }
                head
            }
        };
        // Refuse unproven publication data before even installing a new pin.
        self.session_base_position(artifact, &SessionPinGuard::inert().with_base(base))
            .await?;
        match gate
            .session_bind_or_check(artifact, band, &identity, base)
            .await?
        {
            // FIRST write for this band: arm the release-on-failure guard at the
            // freshly-claimed generation so a subsequent refuse/fail clears the pin
            // GENERATION-CONDITIONED (band-poisoning close, finding 3 ABA-safe).
            hylla_settings::SessionBind::Bound { generation, base } => {
                Ok(
                    SessionPinGuard::bound(gate.clone(), artifact.clone(), band, generation)
                        .with_base(base),
                )
            }
            // Continuation: the atomic generation re-stamp already invalidated any
            // earlier binder's stale clear (the protective action); the original
            // binder owns the pin (its landed rows still need it), so this call
            // clears NOTHING on failure — inert.
            hylla_settings::SessionBind::Matched { base, .. } => {
                Ok(SessionPinGuard::inert().with_base(base))
            }
            hylla_settings::SessionBind::MissingBase => Err(GddToolError::MissingSessionBase),
            hylla_settings::SessionBind::BaseConflict { base: pinned } => {
                Err(GddToolError::SessionBaseConflict {
                    base: pinned,
                    requested: base,
                })
            }
            hylla_settings::SessionBind::Conflict {
                session_id,
                shadow_id,
            } => Err(GddToolError::SessionIdentityMismatch(Box::new(
                SessionIdentityMismatch {
                    artifact: artifact.artifact_id.to_string(),
                    branch: artifact.branch.to_string(),
                    band,
                    bound_session: session_id,
                    bound_shadow: shadow_id,
                    presented_session: identity.session_id.clone(),
                    presented_shadow: identity.shadow_id.clone(),
                },
            ))),
        }
    }

    /// Reads and terminal remedies need identity protection, but do not mint
    /// rows. They remain available to resolve a legacy session with no base.
    async fn enforce_resolution_session(
        &self,
        artifact: &ArtifactRef,
    ) -> Result<SessionPinGuard, GddToolError> {
        let identity = self
            .enforce_write_binding(artifact)?
            .unwrap_or(ShadowSessionIdentity {
                session_id: None,
                shadow_id: None,
            });
        if let Some(gate) = self.trust() {
            let band = self.artifact_head_band(artifact).await?.max(1);
            if let Some(owner) = gate.session_get(artifact, band).await?
                && (owner.session_id != identity.session_id
                    || owner.shadow_id != identity.shadow_id)
            {
                return Err(GddToolError::SessionIdentityMismatch(Box::new(
                    SessionIdentityMismatch {
                        artifact: artifact.artifact_id.to_string(),
                        branch: artifact.branch.to_string(),
                        band,
                        bound_session: owner.session_id,
                        bound_shadow: owner.shadow_id,
                        presented_session: identity.session_id,
                        presented_shadow: identity.shadow_id,
                    },
                )));
            }
        }
        Ok(SessionPinGuard::inert())
    }

    /// Resolve the publication record for the captured exact base before a
    /// file-first leg can mutate disk. Row axes are not publication evidence.
    async fn session_base_position(
        &self,
        artifact: &ArtifactRef,
        pin: &SessionPinGuard,
    ) -> Result<IngestPosition, GddToolError> {
        let base = pin.base.ok_or(GddToolError::MissingSessionBase)?;
        let position = self
            .storage()
            .committed_head_position(artifact, base)
            .await
            .map_err(|error| match error {
                StorageError::IngestPosition(
                    hylla_storage::IngestPositionError::MissingCommittedHead { .. },
                ) => GddToolError::MissingSessionBase,
                other => other.into(),
            })?;
        AxisWindows::open(position)?;
        Ok(position)
    }

    /// Trust anchor for a GDD leg whose node carries NO locator (PDF/EPUB page,
    /// concept summary): nothing to canonicalize, so [`Self::trust_gate`]'s path
    /// predicate cannot run — yet DL-1 confines every GDD surface to trusted
    /// repos, and such a leg still serves HEAD content that no snapshot pin
    /// describes. Enforces what stays checkable without a path: a WIRED gate plus
    /// a `Trusted` root this artifact could actually write under (UNBOUND =
    /// TOFU-eligible, or already bound to it). Fails CLOSED — absent gate, no
    /// `Trusted` row, or every trusted root bound to a RIVAL artifact all refuse
    /// with the located arm's typed `UntrustedRepo` (`trust_required` wire tag).
    /// A refusal asks the owner about the artifact's recorded checkout, as the
    /// located arm does; with no checkout on record there is nothing to ask.
    ///
    /// WEAKER THAN THE LOCATED ARM, deliberately: artifact-granular, never
    /// path-granular, because the node names no path to be granular about.
    async fn artifact_trust_gate(&self, artifact: &ArtifactRef) -> Result<(), GddToolError> {
        let refuse =
            |path: String, reason| GddToolError::Scope(McpError::UntrustedRepo { path, reason });
        let named = || format!("{}@{}", artifact.artifact_id, artifact.branch);
        let Some(gate) = self.trust() else {
            return Err(refuse(named(), Untrusted::NoTrustStore));
        };
        let usable = gate
            .db
            .trust_list(None)
            .await?
            .items
            .into_iter()
            .any(|row| {
                matches!(row.decision, TrustDecision::Trusted)
                    && row
                        .artifact_id
                        .is_none_or(|bound| bound == artifact.artifact_id.as_str())
            });
        if usable {
            return Ok(());
        }
        let Some(root) = gate
            .artifact_root(artifact.artifact_id.as_str(), artifact.branch.as_str())
            .await?
        else {
            return Err(refuse(named(), Untrusted::NoFolderOnRecord));
        };
        let requested = artifact.artifact_id.as_str();
        match gate.binding(&root).await? {
            TrustBinding::Unknown => {
                gate.request(&root).await?;
                Err(refuse(root.into_string(), Untrusted::Asked))
            }
            TrustBinding::Denied => Err(refuse(root.into_string(), Untrusted::Denied)),
            TrustBinding::Trusted {
                root,
                bound_artifact: Some(bound),
            } if bound != requested => Err(GddToolError::TrustBindingMismatch {
                root: root.into_string(),
                bound_artifact: bound,
                requested_artifact: requested.to_string(),
            }),
            // Trusted for this artifact between the list read and now.
            TrustBinding::Trusted { .. } => Ok(()),
        }
    }

    /// The checkout `artifact`'s root-relative path ids resolve against, as
    /// ingest recorded it in settings.db.
    ///
    /// Machine-local by construction: the corpus holds no absolute path (DL-348
    /// item 4), so this is the ONLY binding from an artifact to a directory, and
    /// an absent one REFUSES. It is deliberately not inferred from the trust
    /// table — one trusted directory may cover many artifacts, and picking one
    /// would be a guess that lands bytes in the wrong tree.
    async fn artifact_workdir(&self, artifact: &ArtifactRef) -> Result<Utf8PathBuf, GddToolError> {
        let named = format!("{}@{}", artifact.artifact_id, artifact.branch);
        // NO settings.db is a different fact from an absent ROW, and the two
        // name different fixes: "ingest it here first" cannot work when there is
        // nowhere for ingest to put the row either.
        let gate = self
            .trust()
            .ok_or_else(|| GddToolError::ArtifactRootStoreUnavailable {
                artifact: named.clone(),
            })?;
        gate.artifact_root(artifact.artifact_id.as_str(), artifact.branch.as_str())
            .await?
            .ok_or(GddToolError::ArtifactRootUnknown { artifact: named })
    }

    /// Where a graph path names a file on THIS machine: the artifact's recorded
    /// checkout joined to the root-relative path ids carry since DL-348 item 4.
    ///
    /// An ALREADY-ABSOLUTE path is returned untouched and needs no checkout
    /// record — it is a locator minted before the ruling and it already names a
    /// file, so joining it would be nonsense. That branch is not an
    /// endorsement: the trust gate still decides what may be touched. Nothing
    /// here canonicalizes; [`canonicalize_for_trust`] owns that.
    async fn locate_on_disk(
        &self,
        artifact: &ArtifactRef,
        path: &Utf8Path,
    ) -> Result<Utf8PathBuf, GddToolError> {
        if path.is_absolute() {
            return Ok(path.to_owned());
        }
        Ok(self.artifact_workdir(artifact).await?.join(path))
    }

    /// A file leg's CALLER path, split into the id the graph keys on and the
    /// file on this machine.
    ///
    /// The caller names a file the way the graph does — relative to the artifact
    /// root — so the minted path id matches what ingest mints for the same file.
    /// The containment check runs on the CANONICAL target because a lexically
    /// clean path can still leave the root through a symlink, and the trust gate
    /// passes that whenever the link target is trusted too.
    async fn resolve_leg_path(
        &self,
        artifact: &ArtifactRef,
        raw: &str,
    ) -> Result<LegPath, GddToolError> {
        let rel = root_relative(raw)?;
        refuse_env_path(raw, rel.as_str())?;
        let root = self.artifact_workdir(artifact).await?;
        let disk = root.join(&rel);
        let root_canon = canonicalize_for_trust(root.as_str())?;
        let resolved = canonicalize_for_trust(disk.as_str())?;
        refuse_env_path(raw, resolved.as_str())?;
        if !resolved.starts_with(&root_canon) {
            return Err(GddToolError::PathEscapesArtifactRoot {
                path: raw.to_string(),
                resolved: resolved.into_string(),
                root: root_canon.into_string(),
            });
        }
        Ok(LegPath {
            rel: rel.into_string(),
            disk: disk.into_string(),
        })
    }

    /// The in-process adopted-band key for `(artifact_id, branch, band)` (finding
    /// 4). BAND-SCOPED — NOT artifact-only: an artifact-only claim leaks ACROSS
    /// bands, so after a commit promotes band `N`→`N+1` a NEWLY stranded band
    /// `N+1` would inherit the band-`N` session's claim and take the `!newly`
    /// fast-path, SILENTLY continuing the stranded band without a probe. Scoping to
    /// the band makes each band's crash-recovery decision independent. Shares the
    /// `"{id}\0{branch}"` prefix shape of [`Self::gdd_write_lock`]'s key.
    fn adopted_band_key(artifact: &ArtifactRef, band: i64) -> String {
        format!(
            "{}\u{0}{}\u{0}{}",
            artifact.artifact_id, artifact.branch, band
        )
    }

    /// CRASH-RECOVERY SESSION gate: refuses the FIRST mutating edit this process
    /// issues against a working band it did NOT open this lifetime — the stranded
    /// band a restarted server would otherwise SILENTLY continue (HYLLA.md
    /// universal crash-recovery; the WAL `recover_gdd` converges edit INTENT, but
    /// the working GRAPH rows survive a crash and nothing else inspects them at
    /// boot). Complements — never replaces — the persistent identity registry
    /// ([`Self::enforce_write_session`]): that guards BOUND serves by lagom
    /// identity; THIS covers EVERY serve (incl. UNBOUND) by process lifetime.
    ///
    /// PROBES the working band FIRST, then claims the BAND-SCOPED adoption key
    /// (finding 4) so the crash-recovery decision is per-band, never leaked across
    /// a promoted band:
    /// - probe `None` → a genuinely fresh band at the committed head (`>= 1`): CLAIM
    ///   `(artifact, band)` so the session's own later edits — which WILL see
    ///   working rows — are not self-refused → `Ok`;
    /// - probe `Some(state)` AND `(artifact, state.band)` ALREADY claimed this boot
    ///   (a fresh open or an explicit `hylla_gdd_resume`) → this process's own
    ///   continuation → `Ok`;
    /// - probe `Some(state)` AND that band NOT yet claimed → a stranded band this
    ///   process never opened: REVOKE the speculative claim (so the resume|abandon
    ///   remedy re-evaluates cleanly) and fail-loud [`GddToolError::StaleWorkingBand`]
    ///   carrying `{band, rows, max_seq}` + both remedies. NEVER a silent adoption.
    /// - a probe DRIVER failure propagates untouched (nothing was claimed yet).
    ///
    /// Called by every mutating EDIT leg (AFTER [`Self::enforce_write_session`],
    /// under the operation's GDD guard: SHARED for ordinary legs, EXCLUSIVE for
    /// delete); NOT by commit/abandon/resume — the band-RESOLVING ops, which are
    /// exactly the remedies a stale band needs (they CLEAR the band's claim so a
    /// later re-stranding of the same band re-probes).
    ///
    /// LIMITATION (documented, not silent): the check→claim pair is not atomic
    /// across two CONCURRENT first edits on the SAME already-stranded band — the one
    /// that claims first revokes-and-refuses while the sibling reads its in-flight
    /// claim and proceeds. That is OUT of the ratified single-writer-per-serve model
    /// (HYLLA.md §14.1: ONE stdio serve per agent, requests SEQUENTIAL; cross-process
    /// concurrency on one band is not this in-process gate's job, and nothing
    /// else guards it today). Under that model (sequential first edits) the gate is exact: each
    /// refuses until a resume|abandon lands.
    ///
    /// [`gdd_adopted_bands`]: crate::HyllaServer::gdd_adopted_bands
    async fn guard_fresh_or_adopted_band(
        &self,
        artifact: &ArtifactRef,
    ) -> Result<(), GddToolError> {
        // Probe FIRST: the band the working rows occupy (or the committed head band
        // a fresh session targets, `>= 1`) is the key's band scope. A driver failure
        // propagates with nothing claimed.
        let probe = self.storage().working_band_state(artifact).await?;
        let band = match &probe {
            Some(state) => state.band,
            None => self.artifact_head_band(artifact).await?.max(1),
        };
        let key = Self::adopted_band_key(artifact, band);
        let newly = {
            let mut adopted = self
                .gdd_adopted_bands
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner);
            adopted.insert(key.clone())
        };
        if !newly {
            // This process already opened/adopted THIS band (fresh open or resume) →
            // its own continuation, never a stranded foreign band.
            return Ok(());
        }
        match probe {
            None => Ok(()), // genuinely fresh band — our claim stands.
            Some(state) => {
                // A stranded band this process never opened: REVOKE the speculative
                // claim so the resume|abandon remedy re-evaluates cleanly.
                self.gdd_adopted_bands
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .remove(&key);
                Err(GddToolError::StaleWorkingBand {
                    artifact: artifact.artifact_id.to_string(),
                    branch: artifact.branch.to_string(),
                    band: state.band,
                    rows: state.row_count,
                    max_seq: state.max_seq,
                })
            }
        }
    }

    /// `hylla_gdd_resume`: ADOPTS a crashed session's stranded working band so
    /// editing can continue where it left off — the RESUME remedy for
    /// [`GddToolError::StaleWorkingBand`] (HYLLA.md universal crash-recovery,
    /// resume|abandon). Reads the band state (fail-loud
    /// [`GddToolError::NoWorkingBand`] if none — nothing to resume), then:
    /// - Adopts the captured durable owner generation atomically, retaining its
    ///   exact committed base. A missing base refuses without backfilling it;
    /// - ADOPTS the band in-process (the [`gdd_adopted_bands`] set) so
    ///   [`Self::guard_fresh_or_adopted_band`] lets the next edit through — the
    ///   UNBOUND + bound half.
    ///
    /// The next edit lands at `max_seq + 1` FOR THE SAME identity's continuation
    /// (the StaleSeq CAS enforces it; never a re-mint from seq 1). A resumed
    /// session that instead opens a NEW identity (create / move destination) mints
    /// that identity's own `working(band, 1)` — `next_seq` reports the max-seq
    /// identity's next landing, not a band-wide reservation. `hylla_gdd_commit`
    /// later promotes the WHOLE band (pre-crash rows + resumed edits) as one
    /// snapshot.
    ///
    /// Doubly gated (sol F4, DL-84 S2): authority scope
    /// ([`Self::enforce_write_binding`], pre-read) so a bound spawn resumes ONLY
    /// its pinned artifact/branch, THEN the per-band session-identity registry
    /// so a rival identity cannot hijack a live session's pin. Unbound identity
    /// uses the same NULL-safe comparison. The captured generation protects the
    /// adoption against an intervening claim. Resume touches no disk.
    ///
    /// [`gdd_adopted_bands`]: crate::HyllaServer::gdd_adopted_bands
    async fn run_gdd_resume(
        &self,
        params: GddResumeParams,
    ) -> Result<GddResumeOutput, GddToolError> {
        let artifact = ArtifactRef::new(&params.artifact_id, &params.branch)?;
        // Authority scope gate FIRST: a bound spawn may resume only its pinned
        // artifact/branch, before ANY read.
        self.enforce_write_binding(&artifact)?;

        // Keep band inspection and adoption under the same exclusive guard as
        // commit and abandon. The settings claim also compares its generation.
        let _exclusive_guard = self.gdd_exclusive_guard(&artifact).await;

        let state = self
            .storage()
            .working_band_state(&artifact)
            .await?
            .ok_or_else(|| GddToolError::NoWorkingBand {
                artifact: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
            })?;

        // Band-behind-head gate (MINOR band-ahead residual): the next edit mints
        // `working(head_band, seq)` (see `next_working_snapshot` — a working seq
        // anchors on the CURRENT committed band), so if the committed head advanced
        // PAST the stranded band (`head_band > state.band` — a mode-2-only crash
        // whose clean git tree passed the dirty gate, then a re-ingest promoted the
        // artifact), adopting `state.band` would misreport `next_seq`, self-refuse on
        // the SECOND edit (the guard then probes `head_band`), AND orphan the
        // band-`state.band` rows below head. Fail LOUD to abandon (the single
        // coherent remedy) rather than silently misreport — NO SILENT CAPS.
        let head_band = self.artifact_head_band(&artifact).await?;
        if head_band > state.band {
            return Err(GddToolError::StrandedBandBehindHead {
                artifact: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                band: state.band,
                head_band,
                rows: state.row_count,
            });
        }

        // Resume cannot bypass ownership or invent provenance for an unpinned
        // legacy band. Keep identity checks before the generation-conditioned claim.
        let identity = self
            .enforce_write_binding(&artifact)?
            .unwrap_or(ShadowSessionIdentity {
                session_id: None,
                shadow_id: None,
            });
        let gate = self.trust().ok_or(GddToolError::MissingSessionBase)?;
        let owner = gate
            .session_get(&artifact, state.band)
            .await?
            .ok_or(GddToolError::MissingSessionBase)?;
        if owner.session_id != identity.session_id || owner.shadow_id != identity.shadow_id {
            return Err(GddToolError::SessionIdentityMismatch(Box::new(
                SessionIdentityMismatch {
                    artifact: artifact.artifact_id.to_string(),
                    branch: artifact.branch.to_string(),
                    band: state.band,
                    bound_session: owner.session_id,
                    bound_shadow: owner.shadow_id,
                    presented_session: identity.session_id,
                    presented_shadow: identity.shadow_id,
                },
            )));
        }
        let base = owner.base.ok_or(GddToolError::MissingSessionBase)?;
        // Check publication evidence before changing ownership. Adoption itself
        // compares the captured generation and preserves the stored base atomically.
        let pin = SessionPinGuard::inert().with_base(base);
        self.session_base_position(&artifact, &pin).await?;
        match gate
            .session_adopt(&artifact, state.band, owner.generation, &identity)
            .await?
        {
            hylla_settings::SessionAdopt::Adopted { .. } => {}
            hylla_settings::SessionAdopt::MissingBase => {
                return Err(GddToolError::MissingSessionBase);
            }
            hylla_settings::SessionAdopt::Stale => return Err(GddToolError::StaleSessionAdoption),
        }
        let registry_cleared = false;

        // Adopt in-process so `guard_fresh_or_adopted_band` passes the next edit.
        // BAND-SCOPED on `state.band` (finding 4) — the SAME band the guard's probe
        // reports for the surviving working rows (`Some(state).band`), so the next
        // edit reads the claim as its own continuation rather than re-refusing.
        self.gdd_adopted_bands
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(Self::adopted_band_key(&artifact, state.band));

        let out = GddResumeOutput {
            band: state.band,
            max_seq: state.max_seq,
            next_seq: state.max_seq + 1,
            rows: state.row_count,
            registry_cleared,
        };
        Ok(out)
    }

    async fn run_graph_edit(
        &self,
        params: GraphEditParams,
    ) -> Result<GraphEditOutput, GddToolError> {
        let artifact = ArtifactRef::new(&params.artifact_id, &params.branch)?;
        let scope = Scope::Artifact(artifact.clone());

        match params.leg {
            // Delete's graph-first ordering is deliberately asymmetric with the
            // disk-first edit/create/move legs. It must drain those SHARED legs
            // before reading/closing rows and hold the EXCLUSIVE guard through
            // the final hash-rechecked unlink. Otherwise an edit can land bytes
            // between delete's precheck and close, lose its graph CAS, and leave
            // file-present/node-closed divergence. Acquire EXCLUSIVE directly;
            // never take SHARED and attempt an RwLock upgrade.
            GraphEditLeg::DeleteFile {
                path,
                expected_raw_hash,
            } => {
                let _delete_guard = self.gdd_exclusive_guard(&artifact).await;
                self.run_delete_file(scope, path, expected_raw_hash).await
            }
            // Ordinary file legs retain the SHARED guard: commits/remedies and a
            // delete exclude them, while edit<->edit concurrency still reaches
            // bage's region-hash and storage working-band conflict detection.
            GraphEditLeg::EditRegion { node_id, new_text } => {
                let _edit_guard = self.gdd_edit_guard(&artifact).await;
                self.run_edit_region(scope, node_id, new_text).await
            }
            GraphEditLeg::CreateFile { path, content } => {
                let _edit_guard = self.gdd_edit_guard(&artifact).await;
                self.run_create_file(scope, artifact, path, content).await
            }
            GraphEditLeg::MoveFile {
                from,
                to,
                expected_raw_hash,
            } => {
                let _edit_guard = self.gdd_edit_guard(&artifact).await;
                self.run_move_file(scope, artifact, from, to, expected_raw_hash)
                    .await
            }
        }
    }

    /// Serves `hylla_gdd_read`. Gating is the WRITE legs' minus the LSP gate:
    /// same lagom artifact/branch/session identity (this returns the live bytes
    /// of the very region a write would land in, so a bound spawn must not see
    /// outside the session it may write in), same trust gate before any disk
    /// touch, same `allows_kind` predicate — a read here is the pre-image of an
    /// edit, so what it may show is exactly what the edit legs may touch. NO
    /// `lsp_gate`: that gate exists because a code-landing leg makes a structural
    /// claim the stack must be able to format/lint/serve; reading bytes parses
    /// nothing and makes no such claim, so requiring a configured server would
    /// deny reads of code an agent is allowed to read through every other tool.
    ///
    /// Reads DISK, not the graph's copy, for a located node: disk is what
    /// `Coordinator::apply_edit` CASes against, so anything else could hand back
    /// text whose `region_hash` no longer exists.
    async fn run_gdd_read(&self, params: GddReadParams) -> Result<GddReadOutput, GddToolError> {
        let artifact = ArtifactRef::new(&params.artifact_id, &params.branch)?;
        // Read reach must equal write reach: these are the LIVE working-band bytes
        // an edit lands in, so the BAND-OWNER check the edit legs pass applies here
        // too — the authority binding alone lets a rival bound identity read a band
        // its own edit would be refused. Settled `false` immediately: a read owns no
        // band, so a transiently-bound pin is released (generation-conditioned, so a
        // live owner's pin is never touched).
        self.enforce_resolution_session(&artifact)
            .await?
            .settle(false)
            .await;
        let scope = Scope::Artifact(artifact.clone());
        let node_id = super::search::parse_node_id(params.node_id);
        let node = self.storage().get_node(&scope, &node_id).await?;
        self.scope().check_write(node.core.kind.as_str())?;
        let kind = node.core.kind.to_string();

        let Some(locator) = node.core.locator.clone() else {
            // Trust BEFORE the content is served: this arm returns HEAD bytes no
            // snapshot pin describes, so it may not be the one GDD surface that
            // answers without a trust decision.
            self.artifact_trust_gate(&artifact).await?;
            // A whole-file node has no span: its source lives in `content`
            // (`NodeCore`), which IS the whole-file read. Absent content is LOUD
            // — never an empty-string read of a file that has bytes.
            let text = node
                .core
                .content
                .clone()
                .ok_or_else(|| GddToolError::NotByteAddressable(node_id.to_string()))?;
            return Ok(GddReadOutput {
                node_id: node_id.to_string(),
                kind,
                path: None,
                start_byte: None,
                end_byte: None,
                region_hash: None,
                text,
            });
        };

        // An env file's bytes may be secrets, and this read hands them to the
        // caller: refused as the graph names it and as the disk resolves it,
        // so a symlink cannot read one under another name (DL-408).
        refuse_env_path(locator.file_path.as_str(), locator.file_path.as_str())?;
        // Same resolution as the write legs: the graph's path is root-relative
        // (DL-348 item 4), and a read that resolved it against `cwd` would show
        // an agent bytes no edit could land in.
        let disk_path = self.locate_on_disk(&artifact, &locator.file_path).await?;
        let plan = self.trust_gate(disk_path.as_str(), &artifact).await?;
        let path = plan.target_path().unwrap_or(disk_path.as_str()).to_string();
        refuse_env_path(
            locator.file_path.as_str(),
            canonicalize_for_trust(&path)?.as_str(),
        )?;
        let bytes = std::fs::read(&path).map_err(|source| GddToolError::ReadFailed {
            path: path.clone(),
            source,
        })?;
        let span = bytes
            .get(locator.start_byte as usize..locator.end_byte as usize)
            .ok_or_else(|| GddToolError::ReadFailed {
                path: path.clone(),
                source: std::io::Error::new(
                    std::io::ErrorKind::InvalidData,
                    "locator span reaches past the file's end",
                ),
            })?;
        let text = String::from_utf8(span.to_vec()).map_err(|e| GddToolError::ReadFailed {
            path: path.clone(),
            source: std::io::Error::new(std::io::ErrorKind::InvalidData, e),
        })?;
        Ok(GddReadOutput {
            node_id: node_id.to_string(),
            kind,
            // The GRAPH's path, not the disk one the read rode: `edit_region`
            // answers root-relative, so a read that answered absolute would give
            // an agent two different names for one file and a string no edit leg
            // takes.
            path: Some(locator.file_path.to_string()),
            start_byte: Some(locator.start_byte),
            end_byte: Some(locator.end_byte),
            region_hash: Some(locator.region_hash.as_str().to_string()),
            text,
        })
    }

    /// Drives the `edit_region` leg end to end: fetch the node, gate it by
    /// scope, resolve its locator, run `Coordinator::apply_edit`, then fold the
    /// result into the graph as a GDD WORKING-BAND op set
    /// (`reingest_intersection_working_set`) — every open node of the edited
    /// file, not just the one bage rewrote (§6.7.5:1623) — landed through ONE
    /// atomic `advance_working_set` (DL-5/DL-9/DL-11). A mid-session edit
    /// advances the file's open rows IN PLACE (no per-edit committed mint, no
    /// per-edit history row); a contained-child deletion closes in the SAME
    /// fold. Per-node CAS (working snapshot + `region_hash`) closes the TOCTOU
    /// between the pre-edit read and the write — drift is a LOUD typed
    /// [`GddToolError::WorkingAdvance`], never a silent orphan of the landed
    /// file edit. Per-artifact serialization is structural: the shared
    /// `Coordinator`'s bage per-file lock serializes same-file edits, and the
    /// adapter's single-connection `IMMEDIATE` `advance_working_set` transaction
    /// serializes the graph leg (F3, "single-conn storage") — a loser sees the
    /// winner's advanced seq and fails the CAS loud.
    async fn run_edit_region(
        &self,
        scope: Scope,
        node_id_raw: String,
        new_text: String,
    ) -> Result<GraphEditOutput, GddToolError> {
        // D4b: authority-bind gate FIRST — a bound spawn writing outside its
        // pinned artifact/branch is refused before ANY read/disk/graph op.
        // Identity presence-gated only (DL-82): no output slot threads it yet.
        let artifact = scope
            .artifact()
            .cloned()
            .ok_or(GddToolError::MissingArtifactScope)?;
        // D7/D8: S2 session-identity band pin. The returned guard clears the pin
        // if this (first) write is REFUSED/FAILS below (band-poisoning close),
        // and `settle_write` KEEPS it once the write lands.
        let session_pin = self.enforce_write_session(&artifact).await?;
        // Crash-recovery SESSION gate: refuse the first edit against a stranded
        // working band this process never opened (resume|abandon) — after the
        // authority/identity gate, before any read or mutation.
        self.guard_fresh_or_adopted_band(&artifact).await?;
        let _base_position = self.session_base_position(&artifact, &session_pin).await?;

        let node_id = super::search::parse_node_id(node_id_raw);
        let node = self.storage().get_node(&scope, &node_id).await?;

        // SPEC §1.1.16: writes are symmetrically scope-gated — a node whose
        // `kind` this server's binding denies is rejected BEFORE any file or
        // graph write is attempted.
        self.scope().check_write(node.core.kind.as_str())?;

        let locator = node
            .core
            .locator
            .clone()
            .ok_or_else(|| GddToolError::NotByteAddressable(node_id.to_string()))?;

        // The graph holds a root-relative path (DL-348 item 4); disk needs the
        // checkout it is relative to. Resolved BEFORE the trust gate, because
        // gating the relative string would canonicalize it against this
        // process's `cwd` — a directory that has nothing to do with the artifact.
        let disk_path = self.locate_on_disk(&artifact, &locator.file_path).await?;
        refuse_env_path(locator.file_path.as_str(), locator.file_path.as_str())?;
        refuse_env_path(
            locator.file_path.as_str(),
            canonicalize_for_trust(disk_path.as_str())?.as_str(),
        )?;

        // DL-1/DL-10/DL-12 + D4c: refuse an untrusted repo BEFORE the coordinator
        // touches disk. Canonicalizes the node's real file path first, so a
        // symlinked path cannot escape the trusted subtree. S1: the trust DECISION
        // runs here; the first-write CAS is deferred to `reserve` just before the
        // disk write below (so a mid-flight read failure never leaves a pin).
        let plan = self.trust_gate(disk_path.as_str(), &artifact).await?;

        // L2 (DL-40 · DL-60 fork 8): AFTER trust, refuse a CODE-language edit whose
        // language has no configured LSP; doc + config grammars (Text/Markdown +
        // Json/Yaml/Toml/Xml/Makefile) are exempt. Runs before `reserve` so a
        // refusal leaves nothing pinned. Classifies the CANONICAL target the trust
        // gate resolved (finding 8), never the raw locator alias.
        self.lsp_gate(plan.target_path().unwrap_or(disk_path.as_str()))
            .await?;

        // bage addresses files on disk, so it is handed the resolved path; the
        // graph keeps the relative one, and the fold below puts it back.
        let graph_path = locator.file_path.clone();
        let mut resolver = InMemoryLocatorResolver::new();
        resolver.insert(
            node_id.clone(),
            Locator {
                file_path: disk_path,
                ..locator
            },
        );

        // S1: RESERVE the trusted-root bind immediately before the write — a rival
        // artifact loses the CAS and is rejected here, pre-mutation.
        let reservation = self.reserve(plan, &artifact).await?;
        // DL-86: arm the cancellation guard the instant the pin is held.
        let guard =
            ReservationGuard::new(self.trust().cloned(), artifact.clone(), vec![reservation]);

        // Drive the edit through the server's ONE long-lived GDD coordinator (G2).
        // Its shared `bage::session::Session` holds the per-file lock map that
        // serializes a concurrent same-file edit behind this one — the second
        // either waits and re-resolves under the lock or, if this one already
        // rewrote the region, hard-rejects `RegionConflict`, never a silent
        // interleave (SPEC §6.7.6.1). The resolver is request-scoped; the
        // WAL-backed session lives on `HyllaServer`.
        //
        // F3 (sol r2): drive it OUT of the settle body so the settle learns whether
        // bytes LANDED. `apply_edit`'s post-write variants (`PostEditRead`,
        // `PostEditDrift`, `LandedWalNotCleared`, a path-naming `LeftBehind`) mean
        // the file may ALREADY be rewritten — a subsequent re-ingest failure must RETAIN the trusted-root
        // pin (never release it to a rival); every earlier reject leaves the bytes
        // untouched (`applied_landed_disk` = false → released).
        let applied = self.gdd().apply_edit(&resolver, &node_id, new_text);
        let mutated = applied_landed_disk(&applied);
        // DL-86: disk bytes landed → an abort now PROMOTES the pin, never releases.
        if mutated {
            guard.mark_landed();
        }

        // S1: the whole post-reserve body runs inside one `async {…}` whose
        // `Result` routes through `settle_reservations`, so EVERY failure path —
        // the disk edit, the re-ingest node drain (`row?`), the locator
        // `ok_or_else`, the working-set fold — settles the held reserve (RELEASE on
        // a pre-mutation failure, RETAIN once bytes landed).
        let outcome: Result<GraphEditOutput, GddToolError> = async {
            let applied = applied?;
            // bage echoes back the DISK path it wrote; every graph row and every
            // id below is keyed on the root-relative one, so the result is put
            // back into graph terms before anything reads it. Skipping this both
            // fails the fold's path check and would republish the checkout root
            // into the graph, which is the defect DL-348 item 4 closes.
            let mut edit_result = applied.result;
            edit_result.path = graph_path.as_str().to_owned();

            // Intersection re-ingest (SPEC §6.7.5:1621-1623): one edit shifts the
            // byte offsets of every node AFTER it, changes the CONTENT of every
            // enclosing ancestor and contained child, and invalidates the
            // denormalized file_raw/norm_hash of EVERY node in the file. Pull the
            // whole file's open nodes (indexed `file_path` read) and re-ingest
            // them together against the verified post-edit bytes, so every node's
            // next edit resolves `Exact`, not `Shifted`/`Conflict` off stale data.
            let file_path = node
                .core
                .locator
                .as_ref()
                .ok_or_else(|| GddToolError::NotByteAddressable(node_id.to_string()))?
                .file_path
                .clone();
            let mut file_nodes = Vec::new();
            let mut stream = self.storage().nodes(NodeQuery {
                scope: Some(scope.clone()),
                file_path: Some(file_path),
                ..Default::default()
            });
            while let Some(row) = stream.next().await {
                file_nodes.push(row?);
            }
            drop(stream);

            // Fold the edit into a WORKING-BAND op set (DL-5/DL-9/DL-11) instead
            // of a committed `apply_cas` mint: each surviving node advances IN
            // PLACE (first-edit-vs-in-place inferred by the adapter from the open
            // row's band), each deleted contained child closes at
            // `working(N, next seq)`, all in ONE atomic `advance_working_set`.
            // Every op carries its own pre-edit CAS (working snapshot +
            // `region_hash`), so a drifted row rejects LOUD rather than silently
            // orphaning the landed file edit.
            let ops = reingest_intersection_working_set(
                scope,
                &node_id,
                &file_nodes,
                &edit_result,
                &applied.post_bytes,
            )?;
            self.storage()
                .advance_working_set(ops)
                .await
                .map_err(map_working_set_err)?;

            Ok(GraphEditOutput {
                node_id: node_id.to_string(),
                path: edit_result.path,
                changed_start: edit_result.changed_start as u64,
                changed_end: edit_result.changed_end as u64,
                new_region_hash: edit_result.new_region_hash,
            })
        }
        .await;
        self.settle_write(guard, session_pin, mutated, outcome)
            .await
    }

    /// The `create_file` leg: lands a new file through the Coordinator, then
    /// mints ONE whole-file graph node for it in the same call.
    ///
    /// The file node's `kind` is classified from the path
    /// ([`file_node_kind`]); scope-gated on that kind BEFORE any write
    /// (SPEC §1.1.16). A pre-existing path hard-rejects ([`GddToolError::Exists`],
    /// no clobber). Sub-file structure of the created file is a separate
    /// structural-ingest concern (G3), not part of a bare create.
    ///
    /// The node opens at `working(head_band, 1)` — a mid-session WORKING
    /// snapshot inside the artifact's CURRENT committed band, NEVER a fresh
    /// committed mint (DL-9/DL-11): a whole-file create is an uncommitted edit
    /// that `hylla_gdd_commit` re-stamps into band `head_band+1` later. Opening
    /// at the working band keeps the create VISIBLE at HEAD yet absent from any
    /// prior committed `as_of` read.
    async fn run_create_file(
        &self,
        scope: Scope,
        artifact: ArtifactRef,
        path: String,
        content: String,
    ) -> Result<GraphEditOutput, GddToolError> {
        // D4b: authority-bind gate BEFORE trust/scope and BEFORE bage writes
        // bytes — a bound spawn creating outside its pinned artifact/branch is
        // refused with nothing touched. Identity presence-gated only (DL-82).
        // D7/D8: S2 band pin; guard clears it on a refused/failed first write.
        let session_pin = self.enforce_write_session(&artifact).await?;
        // Crash-recovery SESSION gate: refuse the first edit against a stranded
        // working band this process never opened (resume|abandon).
        self.guard_fresh_or_adopted_band(&artifact).await?;
        let _base_position = self.session_base_position(&artifact, &session_pin).await?;
        // DL-1/DL-10/DL-12 + D4c: refuse an untrusted repo BEFORE bage writes
        // bytes. S1: the trust DECISION runs here; the first-write CAS is deferred
        // to `reserve` just before the disk write (so the scope/Exists rejects
        // below never leave a pin).
        let LegPath { rel: path, disk } = self.resolve_leg_path(&artifact, &path).await?;
        let plan = self.trust_gate(&disk, &artifact).await?;
        // L2 (DL-40 · DL-60 fork 8): AFTER trust, refuse a CODE-language create
        // whose language has no configured LSP; doc + config grammars (`.txt`,
        // `LICENSE`, `Cargo.toml`, `*.yml`, `Makefile`, …) are exempt and proceed
        // in bage's whole-file/structural mode. Nothing pinned yet. Classifies the
        // CANONICAL target the trust gate resolved (finding 8), not the raw alias.
        self.lsp_gate(plan.target_path().unwrap_or(&disk)).await?;
        let kind = file_node_kind(&path);
        self.scope().check_write(kind)?;

        let node_id = NodeIdBuilder::new(&artifact).segment(path.as_str()).build();

        // V7 divergence guard: reject a create over an identity that ALREADY has
        // an open row BEFORE bage touches disk, so a graph-leg conflict never
        // strands created bytes on disk with no graph node (the F2 disk/graph
        // divergence class). This moves the common conflict AHEAD of the disk
        // mutation; the atomic `Open` op below re-checks open-row absence under
        // the write lock, so a row appearing between this pre-check and the fold
        // is still caught LOUD (`AlreadyOpen`), leaving at most the same
        // file-first residual `edit_region` accepts.
        self.refuse_open_identity(&scope, &node_id, &path).await?;

        // S1: RESERVE the trusted-root bind immediately before the disk write — a
        // rival artifact loses the CAS and is rejected here, pre-mutation.
        let reservation = self.reserve(plan, &artifact).await?;
        // DL-86: arm the cancellation guard the instant the pin is held.
        let guard =
            ReservationGuard::new(self.trust().cloned(), artifact.clone(), vec![reservation]);

        // Whole-file create through the same server-owned coordinator (G2): one
        // durable WAL home + one per-file lock map for every leg. Runs AFTER the
        // pre-check so the common reject never leaves created bytes behind.
        //
        // F3 (sol r2): driven OUT of the settle body so the settle learns whether
        // bytes LANDED. `create_file` `Ok` = the new file is ON DISK; a subsequent
        // `next_working`/locator/open failure must RETAIN the trusted-root pin
        // (never release it to a rival). An `Exists`/format/parse reject writes
        // NOTHING (`Ok` = false → released).
        let created = self.gdd().create_file(&disk, &content);
        let mutated = created.is_ok();
        // DL-86: file bytes landed → an abort now PROMOTES the pin, never releases.
        if mutated {
            guard.mark_landed();
        }

        // S1: post-reserve body in one `async {…}` → `settle_reservations`, so a
        // failed create, the `next_working` read, the locator build, OR the graph
        // open all settle the held reserve (RELEASE pre-mutation, RETAIN once the
        // file landed).
        let outcome: Result<GraphEditOutput, GddToolError> = async {
            // bage answers with the disk path; the graph keys on the relative one.
            let mut edit = created?;
            edit.path = path.clone();

            // Open ABOVE any CLOSED history this identity already holds in the
            // band (a prior create→delete on the same path), not blindly at seq
            // 1: a fixed seq-1 open would overlap / resurrect a closed delete row
            // (V2b-F1).
            let start = self
                .next_working(&artifact, &scope, &[], std::slice::from_ref(&node_id))
                .await?;
            let locator = whole_file_locator_from(&edit)?;
            let node = Node {
                core: NodeCore {
                    id: node_id.clone(),
                    scope: scope.clone(),
                    kind: kind.into(),
                    name: file_node_name(&path).into(),
                    locator: Some(locator),
                    content: None,
                    veracity: None,
                    embedding_rejected: false,
                    external_calls: Vec::new(),
                    split_label: None,
                    structural_only: false,
                },
                version: SnapshotWindow::open(start),
                axes: AxisWindows::open(_base_position)?,
                enrichment: None,
            };

            // Graph leg: OPEN a fresh working-band row via `advance_working_set`,
            // NOT `apply`. `apply`'s V7 committed-only guard TYPED-REJECTS a
            // working-band `version_start` once the artifact has committed
            // history (head band >= 1) — the common post-ingest path — so a
            // create-after-ingest went through `apply` would fail structurally.
            // The `Open` op writes the working row directly (DL-9).
            self.storage()
                .advance_working_set(vec![WorkingSetOp::Open(WorkingOpen {
                    node,
                    position: _base_position,
                })])
                .await
                .map_err(map_working_set_err)?;

            Ok(whole_file_output(node_id, &edit))
        }
        .await;
        self.settle_write(guard, session_pin, mutated, outcome)
            .await
    }

    /// The `delete_file` leg: closes the version window of every open node under
    /// the path via a WORKING-BAND fold, THEN drift-gated unlinks through the
    /// Coordinator — graph-close BEFORE the destructive disk op.
    ///
    /// Routed through `advance_working_set` [`WorkingSetOp::Close`], NEVER `apply`
    /// (mirrors `move`'s source-close): `apply`'s V7 committed-only guard
    /// TYPED-REJECTS a node whose open row carries a WORKING-band `version_start`
    /// — the created-or-edited-after-ingest class (`working(1, seq)`) — so a
    /// delete-after-ingest driven through `apply` would fail the graph write AFTER
    /// the disk unlink, unlinking the file then leaving the node open at HEAD
    /// (the F2 disk/graph divergence). Each node's `Close` CAS-anchors its OWN
    /// open row's snapshot + `region_hash` and closes at its OWN derived
    /// `working(N, seq+1)` (a committed open row closes at `working(N, 1)`; an
    /// already-working row — a create/edit this session — at `working(N, seq+1)`),
    /// so a created-this-session node closes cleanly too. NO successor row (DL-11):
    /// the deletion is VISIBLE at HEAD yet the node stays readable at any prior
    /// committed `as_of`; `hylla_gdd_commit` re-stamps the band later.
    ///
    /// Ordering is divergence-free (never `move`'s file-first residual): (1) an
    /// UNLOCATED node fails LOUD before ANY mutation; (2) [`Self::gdd`]'s
    /// non-destructive [`hylla_gdd::Coordinator::verify_raw_hash`] hard-rejects a
    /// stale `expected_raw_hash` touching NEITHER graph NOR disk; (3) the atomic
    /// working-band fold closes the graph — a rejected fold (CAS drift) leaves the
    /// file PRESENT and the node OPEN; (4) only then does bage unlink. Every open
    /// node's kind is scope-gated BEFORE any mutation (SPEC §1.1.16).
    async fn run_delete_file(
        &self,
        scope: Scope,
        path: String,
        expected_raw_hash: String,
    ) -> Result<GraphEditOutput, GddToolError> {
        // D4b: authority-bind gate FIRST — a bound spawn deleting outside its
        // pinned artifact/branch is refused before the drift gate / graph close
        // / disk unlink. Identity presence-gated only (DL-82).
        let artifact = scope
            .artifact()
            .cloned()
            .ok_or(GddToolError::MissingArtifactScope)?;
        // D7/D8: S2 band pin; guard clears it on a refused/failed first write.
        let session_pin = self.enforce_write_session(&artifact).await?;
        // Crash-recovery SESSION gate: refuse the first edit against a stranded
        // working band this process never opened (resume|abandon).
        self.guard_fresh_or_adopted_band(&artifact).await?;
        let _base_position = self.session_base_position(&artifact, &session_pin).await?;
        // DL-1/DL-10/DL-12 + D4c: refuse an untrusted repo BEFORE the drift gate
        // / graph close / disk unlink — no state is read or mutated first. S1: the
        // trust DECISION runs here; the first-write CAS is deferred to `reserve`
        // just before the graph close (so the scope/drift rejects never leave a pin).
        let LegPath { rel: path, disk } = self.resolve_leg_path(&artifact, &path).await?;
        let plan = self.trust_gate(&disk, &artifact).await?;
        let nodes = self.open_nodes_at(&scope, &path).await?;
        // Scope-gate every kind before ANY mutation (SPEC §1.1.16).
        for n in &nodes {
            self.scope().check_write(n.core.kind.as_str())?;
        }

        // Build the working-band CLOSE fold BEFORE touching disk: an UNLOCATED
        // node (no `region_hash` to CAS) is a typed fail-loud HERE, ahead of the
        // unlink (mirrors `move`'s source-close). Each open row closes at its own
        // derived working snapshot via the CAS on its current snapshot + hash.
        let mut ops = Vec::with_capacity(nodes.len());
        for n in &nodes {
            let region_hash = n
                .core
                .locator
                .as_ref()
                .ok_or_else(|| GddToolError::NotByteAddressable(n.core.id.to_string()))?
                .region_hash
                .clone();
            ops.push(WorkingSetOp::Close(WorkingClose {
                scope: scope.clone(),
                id: n.core.id.clone(),
                expected_snapshot: n.version.version_start,
                expected_region_hash: region_hash,
            }));
        }

        // Drift gate WITHOUT unlinking, ahead of the graph close: a stale hash
        // rejects touching neither graph nor disk (keeps the graph node open on
        // drift), so the close below never fires on a drifted delete.
        self.gdd().verify_raw_hash(&disk, &expected_raw_hash)?;

        // S1: RESERVE the trusted-root bind immediately before the first mutation
        // (the graph close) — a rival artifact loses the CAS, rejected pre-mutation.
        let reservation = self.reserve(plan, &artifact).await?;

        // The graph close is the DURABLE mutation (sol r3 finding 2): once it lands,
        // a following disk-unlink failure must RETAIN the pin (the graph already
        // advanced), never release it to a rival. Track it so `settle_reservations`
        // discriminates a post-close unlink failure (RETAIN) from a graph-close
        // failure (RELEASE — nothing durable).
        // DL-86: arm the cancellation guard the instant the pin is held.
        let guard =
            ReservationGuard::new(self.trust().cloned(), artifact.clone(), vec![reservation]);
        let mut graph_closed = false;
        let outcome: Result<GraphEditOutput, GddToolError> = async {
            // Graph close BEFORE the disk unlink: a rejected working-band fold
            // leaves the file present AND the node open — never a stranded unlink.
            // Empty when no graph node exists under the path (a bare on-disk file);
            // then only the unlink runs and no graph reject is possible.
            if !ops.is_empty() {
                // DL-86 (finding 5): mark BEFORE the durable await — an abort
                // parked at the advance await AFTER its txn commits must PROMOTE
                // the pin, never RELEASE it to a rival (the release-after-commit
                // blocker; run_gdd_commit already marks pre-await). A spurious mark
                // on a not-yet-committed abort is conservative-safe (a
                // same-artifact durable self-pin, reconcilable). The normal Err
                // path still RELEASES: `graph_closed` (below, only on success)
                // drives settle's retain, not this abort-only flag.
                guard.mark_landed();
                self.storage()
                    .advance_working_set(ops)
                    .await
                    .map_err(map_working_set_err)?;
                graph_closed = true;
            }

            // Disk unlink LAST — only after the graph close committed. bage
            // re-checks the drift gate under its per-file lock; an external writer
            // racing the tiny window since `verify_raw_hash` is the file-first
            // residual every leg tolerates, never a single-writer divergence.
            self.gdd().delete_file(&disk, &expected_raw_hash)?;

            Ok(GraphEditOutput {
                node_id: String::new(),
                path,
                changed_start: 0,
                changed_end: 0,
                new_region_hash: String::new(),
            })
        }
        .await;
        // RETAIN when the graph close landed (durable) — a post-close unlink
        // failure keeps the pin; a pre-close failure releases it.
        self.settle_write(guard, session_pin, graph_closed, outcome)
            .await
    }

    /// The `move_file` leg: drift-gated relocate through the Coordinator, then a
    /// SINGLE atomic working-band fold (`advance_working_set`) that CLOSEs the
    /// source path's open nodes and OPENs a fresh whole-file node at the
    /// destination — never `apply` (whose V7 committed-only guard rejects a
    /// working-band open once the artifact has committed history, the create/
    /// move-after-ingest break this unit fixes).
    ///
    /// Migrating the identities of the source file's CONTAINED nodes (so their
    /// edges survive under the new path) is G10's rename composition; a bare
    /// move here reflects the file as a single whole-file node.
    ///
    /// The destination OPENs at [`Self::next_working`] (a WORKING snapshot in the
    /// current committed band, above the source seqs AND any closed dest history,
    /// V2b-F1); each source CLOSEs at its OWN `working(N, seq+1)` derived by the
    /// fold — for the common single-source relocate these coincide, so the source
    /// closes exactly where the destination opens. A mid-session relocate, NEVER a
    /// committed mint (DL-9); `hylla_gdd_commit` re-stamps the band later.
    async fn run_move_file(
        &self,
        scope: Scope,
        artifact: ArtifactRef,
        from: String,
        to: String,
        expected_raw_hash: String,
    ) -> Result<GraphEditOutput, GddToolError> {
        // D4b: authority-bind gate FIRST — a bound spawn moving outside its
        // pinned artifact/branch is refused before any trust/coordinator/disk
        // op. Identity presence-gated only (DL-82).
        // D7/D8: S2 band pin; guard clears it on a refused/failed first write.
        let session_pin = self.enforce_write_session(&artifact).await?;
        // Crash-recovery SESSION gate: refuse the first edit against a stranded
        // working band this process never opened (resume|abandon).
        self.guard_fresh_or_adopted_band(&artifact).await?;
        let _base_position = self.session_base_position(&artifact, &session_pin).await?;
        // DL-1/DL-10/DL-12 + D4c: BOTH endpoints must be trusted — a relocate
        // reads the source AND writes bytes at the destination — checked BEFORE
        // any coordinator/disk op. S1: the trust DECISIONS run here; the first-write
        // CAS for each endpoint is deferred to `reserve` just before the disk move
        // (so the scope/Exists rejects below never leave a pin).
        let LegPath {
            rel: from,
            disk: from_disk,
        } = self.resolve_leg_path(&artifact, &from).await?;
        let LegPath {
            rel: to,
            disk: to_disk,
        } = self.resolve_leg_path(&artifact, &to).await?;
        let plan_from = self.trust_gate(&from_disk, &artifact).await?;
        let plan_to = self.trust_gate(&to_disk, &artifact).await?;
        // L2 (DL-40 · DL-60 fork 8): AFTER trust, LSP-gate ONLY the DESTINATION (it
        // mints a code-kind node, like `create`); the SOURCE is a hash-gated
        // whole-file relocate with no structural claim — a REMOVAL leg, never
        // gated. Doc + config dest grammars are exempt. Classifies the CANONICAL
        // destination the trust gate resolved (finding 8), not the raw alias.
        self.lsp_gate(plan_to.target_path().unwrap_or(&to_disk))
            .await?;
        let to_kind = file_node_kind(&to);
        self.scope().check_write(to_kind)?;
        let from_nodes = self.open_nodes_at(&scope, &from).await?;
        for n in &from_nodes {
            self.scope().check_write(n.core.kind.as_str())?;
        }

        let to_id = NodeIdBuilder::new(&artifact).segment(to.as_str()).build();

        // V7 divergence guard (as `create_file`): reject a move whose
        // DESTINATION identity already has an open row BEFORE bage relocates on
        // disk, so a graph-leg conflict never strands relocated bytes.
        self.refuse_open_identity(&scope, &to_id, &to).await?;

        // S1: RESERVE both endpoints' binds immediately before the disk move — a
        // rival loses the CAS, rejected pre-mutation. A failed SECOND reserve
        // releases the first (never leaks a partial reserve pair).
        let reservation_from = self.reserve(plan_from, &artifact).await?;
        let reservation_to = match self.reserve(plan_to, &artifact).await {
            Ok(r) => r,
            Err(e) => {
                self.release_reservation(&reservation_from, &artifact).await;
                return Err(e);
            }
        };
        // DL-86: arm the cancellation guard over BOTH held pins (built AFTER both
        // reserves won, so the second-reserve-failure path above still releases
        // the first synchronously).
        let guard = ReservationGuard::new(
            self.trust().cloned(),
            artifact.clone(),
            vec![reservation_from, reservation_to],
        );

        // V7: the disk relocate precedes the uncommitted graph fold below; a
        // source-row drift between the `open_nodes_at` read and the atomic fold is
        // refused LOUD (`WorkingAdvance`) after the relocate landed — the same
        // file-first residual `edit_region` accepts. Full two-phase rollback is
        // routed to V7 (F2), out of scope here.
        //
        // F3 (sol r2): driven OUT of the settle body so the settle learns whether
        // bytes LANDED. `move_file` `Ok` = the relocate is ON DISK; a subsequent
        // `next_working`/locator/fold failure must RETAIN BOTH trusted-root pins
        // (never release to a rival). A drift/Exists/NotFound reject moves NOTHING
        // (`Ok` = false → released).
        let moved = self
            .gdd()
            .move_file(&from_disk, &to_disk, &expected_raw_hash);
        let mutated = moved.is_ok();
        // DL-86: disk relocate landed → an abort now PROMOTES both pins.
        if mutated {
            guard.mark_landed();
        }

        // S1: post-reserve body (BOTH reserves won) in one `async {…}` →
        // `settle_reservations`, so the relocate, the `next_working` read, the
        // locator builds, the source `ok_or_else`, AND the fold each settle BOTH
        // held reserves (RELEASE pre-mutation, RETAIN once the relocate landed).
        let outcome: Result<GraphEditOutput, GddToolError> = async {
            // bage answers with the disk path; the graph keys on the relative one.
            let mut moved = moved?;
            moved.dest.path = to.clone();

            // The destination identity may hold CLOSED history (a move INTO a
            // previously-deleted path): `to_id` rides as a `fresh_ids` consult so
            // its open lands ABOVE that closed window AND above the source seqs
            // (V2b-F1).
            let next = self
                .next_working(&artifact, &scope, &from_nodes, std::slice::from_ref(&to_id))
                .await?;
            let locator = whole_file_locator_from(&moved.dest)?;
            let dest = Node {
                core: NodeCore {
                    id: to_id.clone(),
                    scope: scope.clone(),
                    kind: to_kind.into(),
                    name: file_node_name(&to).into(),
                    locator: Some(locator),
                    content: None,
                    veracity: None,
                    embedding_rejected: false,
                    external_calls: Vec::new(),
                    split_label: None,
                    structural_only: false,
                },
                version: SnapshotWindow::open(next),
                axes: AxisWindows::open(_base_position)?,
                enrichment: None,
            };

            // ONE atomic working-band fold (DL-9/DL-11): CLOSE each source open
            // row + OPEN the destination, all-or-nothing. Routed through
            // `advance_working_set`, NOT `apply` — a source CREATED-then-moved
            // carries a working `version_start` `apply`'s V7 guard rejects, and
            // the destination is a working-band OPEN `apply` rejects once the
            // artifact has committed history. Each source Close CAS-anchors its
            // own open row's snapshot + `region_hash` (whole-file/contained
            // source nodes are always located); a lone unlocated source is a
            // typed fail-loud.
            let mut ops = Vec::with_capacity(from_nodes.len() + 1);
            for n in &from_nodes {
                let region_hash = n
                    .core
                    .locator
                    .as_ref()
                    .ok_or_else(|| GddToolError::NotByteAddressable(n.core.id.to_string()))?
                    .region_hash
                    .clone();
                ops.push(WorkingSetOp::Close(WorkingClose {
                    scope: scope.clone(),
                    id: n.core.id.clone(),
                    expected_snapshot: n.version.version_start,
                    expected_region_hash: region_hash,
                }));
            }
            ops.push(WorkingSetOp::Open(WorkingOpen {
                node: dest,
                position: _base_position,
            }));
            self.storage()
                .advance_working_set(ops)
                .await
                .map_err(map_working_set_err)?;

            Ok(whole_file_output(to_id, &moved.dest))
        }
        .await;
        self.settle_write(guard, session_pin, mutated, outcome)
            .await
    }

    /// The `add_node` leg: mints ONE graph-only working-band node (no file leg,
    /// `locator: None` always — a located node comes from ingest / the file
    /// legs, never a shadow-metadata mint). Trust-gates `repo_path` (§0), scope-
    /// gates `kind`, V7-guards a pre-existing identity, then OPENs above any
    /// closed history the identity holds (V2b-F1, via `next_working`'s fresh-id
    /// consult) through the atomic working-band leg — NOT `apply` (whose V7
    /// committed-only guard rejects a working-band open once the artifact has
    /// committed history).
    async fn run_add_node(
        &self,
        params: GraphEditAddNodeParams,
    ) -> Result<GraphEditMetaOutput, GddToolError> {
        // D4b: resolve the pinned-scope target FIRST (pure validation, no IO),
        // then the authority-bind gate BEFORE trust/scope/graph — a bound spawn
        // minting outside its pinned artifact/branch is refused with nothing
        // touched. Identity presence-gated only (DL-82).
        let (artifact, scope) = resolve_meta_scope(
            params.corpus,
            params.artifact_id.as_deref(),
            params.branch.as_deref(),
        )?;
        // DL-405, DL-408: a node named for an env file would carry what the
        // caller sends as that file's content into the graph.
        refuse_env_path(&params.segment, &params.segment)?;
        refuse_env_path(&params.name, &params.name)?;
        // U4 finding 6: hold the SHARED edit guard BEFORE `enforce_write_session`
        // derives the band — a racing commit must not promote N->N+1 between the
        // band read and this write (mirrors `run_graph_edit`, which takes the guard
        // before dispatch). Excluded during a commit's scan->promote window
        // (band-race close), but concurrent edits still race each other's CAS.
        let _edit_guard = self.gdd_edit_guard(&artifact).await;
        // D7/D8: S2 band pin (derived UNDER the guard); the returned guard clears
        // it if this first write is refused/fails below (band-poisoning close).
        let session_pin = self.enforce_write_session(&artifact).await?;
        // Crash-recovery SESSION gate: refuse the first edit against a stranded
        // working band this process never opened (resume|abandon).
        self.guard_fresh_or_adopted_band(&artifact).await?;
        let _base_position = self.session_base_position(&artifact, &session_pin).await?;
        // S1: the trust DECISION runs here; the first-write CAS is deferred to
        // `reserve` just before the advance (so the scope/Exists rejects below
        // never leave a pin).
        let plan = self.trust_gate(&params.repo_path, &artifact).await?;
        self.scope().check_write(&params.kind)?;

        let node_id = NodeIdBuilder::new(&artifact)
            .segment(params.segment.as_str())
            .build();
        // V7 divergence guard: an identity that already has an open row is a
        // LOUD `Exists`, never a silent clobber (the atomic Open re-checks under
        // the write lock).
        self.refuse_open_identity(&scope, &node_id, node_id.as_str())
            .await?;

        // OPEN above any CLOSED history this identity holds (a prior
        // add→remove), never blindly at seq 1 (V2b-F1).
        let start = self
            .next_working(&artifact, &scope, &[], std::slice::from_ref(&node_id))
            .await?;
        // S1: RESERVE the trusted-root bind immediately before the advance — a
        // rival artifact loses the CAS and is rejected here, pre-mutation.
        let reservation = self.reserve(plan, &artifact).await?;
        // DL-86: arm the cancellation guard the instant the pin is held.
        let guard =
            ReservationGuard::new(self.trust().cloned(), artifact.clone(), vec![reservation]);
        let node = Node {
            core: NodeCore {
                id: node_id.clone(),
                scope: scope.clone(),
                kind: params.kind.into(),
                name: params.name.into(),
                // Shadow metadata is graph-only: located nodes come from the
                // file legs / ingest, so a mode-2 mint is deliberately
                // byte-address-less.
                locator: None,
                content: params.content,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(start),
            axes: AxisWindows::open(_base_position)?,
            enrichment: None,
        };
        // S1: route the atomic mint through `settle_reservations` — Ok RETAINS the
        // pin as the durable TOFU claim (sol r3 finding 2: the success path MUST
        // settle, else the next open reaps the never-settled ref), a rejected
        // (atomic) advance RELEASES it (nothing landed). No `durable_mutation`
        // flag: the single advance is all-or-nothing, so Ok-vs-Err is the whole
        // discriminator.
        let outcome: Result<GraphEditMetaOutput, GddToolError> = async {
            // DL-86 (finding 5): mark BEFORE the durable await — an abort at the
            // advance await AFTER its txn commits must PROMOTE, never RELEASE (the
            // release-after-commit blocker). The normal Err path still releases:
            // settle uses `durable_mutation: false` + the Err outcome, NOT this
            // abort-only flag.
            guard.mark_landed();
            let reports = self
                .storage()
                .advance_working_set(vec![WorkingSetOp::Open(WorkingOpen {
                    node,
                    position: _base_position,
                })])
                .await
                .map_err(map_working_set_err)?;
            Ok(GraphEditMetaOutput {
                node_id: node_id.to_string(),
                snapshot: reports[0].new_snapshot.value(),
            })
        }
        .await;
        self.settle_write(guard, session_pin, false, outcome).await
    }

    /// The `add_edge` leg: mints ONE graph-only working-band edge between two
    /// EXISTING endpoints (both `get_node`-grounded and scope-gated — an
    /// ungrounded edge is a LOUD fail, never a dangling relationship).
    ///
    /// SAME-SCOPE ONLY (MVP; per-endpoint scope = DEFERRED AF24): BOTH endpoints
    /// are grounded under the ONE `resolve_meta_scope` result — this leg mints
    /// edges WITHIN a single resolved scope. The model (`edge.rs` AF8) permits
    /// cross-scope endpoint shapes (e.g. an `expresses` edge artifact→corpus),
    /// but those are NOT minted here: a corpus-scoped `to` (or `from`) is
    /// ABSENT under the resolved artifact scope, so `get_node` fails loud as
    /// [`StorageError::NodeNotFound`] whose Display NAMES the searched scope
    /// (so an "exists elsewhere" endpoint is diagnosable, never silently
    /// masqueraded as a dangling mint). Cross-scope concept shapes mint via the
    /// hylla-concept `submit` path, not this GDD leg.
    ///
    /// MINT-ONLY
    /// (D3s-1a): the edge opens at the caller-predicted `working(max(head,1), 1)`;
    /// a re-add-after-remove IN-BAND (seq 1 lands at/behind the closed window's
    /// boundary) is a single, bounded, deterministic retry one seq PAST that
    /// boundary (`BackwardOpen.latest`), matching the "caller re-resolves and
    /// retries" contract. A second failure propagates typed — never an unbounded
    /// spin.
    ///
    /// KNOWN LIMITATION (add-edge-endpoint-TOCTOU, DEFERRED): endpoint grounding
    /// (`get_node` on both `from`/`to`, below) runs on a SEPARATE connection
    /// OUTSIDE the `EdgeOpen` write txn, and the edge-open gate
    /// (`validate_and_plan_edge_open`) checks the EDGE identity's own history
    /// only — there is NO endpoint foreign key in the schema. So a concurrent
    /// `Close(endpoint)` landing BETWEEN this grounding and the `EdgeOpen` commit
    /// can persist a dangling working edge: the "absent endpoints always fail
    /// loud" guarantee holds under sequential use but is NOT concurrency-safe.
    /// Acceptable for MVP GDD (single-session, trusted repo); a real fix needs
    /// in-txn endpoint existence (endpoint FK or same-txn re-check).
    async fn run_add_edge(
        &self,
        params: GraphEditAddEdgeParams,
    ) -> Result<GraphEditEdgeOutput, GddToolError> {
        // D4b (closes the former MAJOR-3 target-binding gap): resolve the
        // pinned-scope target FIRST, then the authority-bind gate BEFORE
        // trust/scope/graph — a bound spawn's `(artifact_id, branch)` is now
        // constrained to its pinned identity, not just the `repo_path` trust
        // decision. A stray-artifact edge mint is refused with nothing touched.
        // Identity presence-gated only (DL-82).
        let (artifact, scope) = resolve_meta_scope(
            params.corpus,
            params.artifact_id.as_deref(),
            params.branch.as_deref(),
        )?;
        // U4 finding 6: hold the SHARED edit guard BEFORE `enforce_write_session`
        // derives the band — a racing commit must not promote N->N+1 between the
        // band read and this write (mirrors `run_graph_edit`, which takes the guard
        // before dispatch). Excluded during a commit's scan->promote window
        // (band-race close), but concurrent edits still race each other's CAS.
        let _edit_guard = self.gdd_edit_guard(&artifact).await;
        // D7/D8: S2 band pin (derived UNDER the guard); the returned guard clears
        // it if this first write is refused/fails below (band-poisoning close).
        let session_pin = self.enforce_write_session(&artifact).await?;
        // Crash-recovery SESSION gate: refuse the first edit against a stranded
        // working band this process never opened (resume|abandon).
        self.guard_fresh_or_adopted_band(&artifact).await?;
        let _base_position = self.session_base_position(&artifact, &session_pin).await?;
        // S1: the trust DECISION runs here; the first-write CAS is deferred to
        // `reserve` just before the advance (so the endpoint-grounding/validate
        // failures below never leave a pin — the F3 `failed_write_does_not_pin`
        // guarantee).
        let plan = self.trust_gate(&params.repo_path, &artifact).await?;
        let edge_family = EdgeFamily::from_token(&params.edge_family).ok_or_else(|| {
            GddToolError::UnknownEdgeFamily {
                token: params.edge_family.clone(),
            }
        })?;
        let from = super::search::parse_node_id(params.from.as_str());
        let to = super::search::parse_node_id(params.to.as_str());

        // Endpoint grounding: both must exist, both kinds scope-gated, BEFORE
        // any write (fail-loud on a dangling endpoint).
        let from_node = self.storage().get_node(&scope, &from).await?;
        let to_node = self.storage().get_node(&scope, &to).await?;
        self.scope().check_write(from_node.core.kind.as_str())?;
        self.scope().check_write(to_node.core.kind.as_str())?;

        let tier = parse_confidence_tier(params.confidence_tier.as_deref())?;
        let relation_kind = params.relation_kind.clone();

        // Predict working(max(head,1), 1): no edge-history port to consult, so
        // the band is derived and the seq starts at 1 (a re-add's `BackwardOpen`
        // drives the single retry below).
        let next = self.next_working(&artifact, &scope, &[], &[]).await?;
        // Borrow-only builder (an `Fn`, so it is callable for BOTH the initial
        // mint and the single retry — a `move` async closure would be `FnOnce`).
        let build = |snap: Snapshot| -> Result<Edge, GddToolError> {
            let edge = Edge {
                from: from.clone(),
                to: to.clone(),
                edge_family,
                relation_kind: relation_kind.clone().map(Into::into),
                scope: scope.clone(),
                algo_provenance: MODE2_EDGE_PROVENANCE.into(),
                confidence: params.confidence,
                confidence_tier: tier,
                veracity: None,
                span: None,
                version: SnapshotWindow::open(snap),
                axes: AxisWindows::open(_base_position)?,
            };
            edge.validate()?;
            Ok(edge)
        };

        // Build (and validate) the initial edge BEFORE the reserve, so a validate
        // failure never leaves a pin (S1 `failed_write_does_not_pin`).
        let first_edge = build(next)?;
        // S1: RESERVE the trusted-root bind immediately before the advance — a
        // rival artifact loses the CAS and is rejected here, pre-mutation.
        let reservation = self.reserve(plan, &artifact).await?;
        // DL-86: arm the cancellation guard the instant the pin is held.
        let guard =
            ReservationGuard::new(self.trust().cloned(), artifact.clone(), vec![reservation]);

        // S1: the mint (with the single in-band re-add retry) + output build run
        // inside one `async {…}` routed through `settle_reservations` — Ok RETAINS
        // the pin as the durable TOFU claim (the success path MUST settle, sol r3
        // finding 2: an unsettled ref is reaped on the next open), any reject
        // RELEASES it (each advance is atomic — nothing landed).
        let outcome: Result<GraphEditEdgeOutput, GddToolError> = async {
            // DL-86 (finding 5): mark BEFORE the durable await(s) — covers BOTH the
            // initial mint and the single in-band re-add retry below, so an abort
            // parked at either advance await AFTER its txn commits PROMOTES the pin,
            // never RELEASES it (the release-after-commit blocker). The normal Err
            // path still releases (settle uses `durable_mutation: false` + Err).
            guard.mark_landed();
            let reports = match self
                .storage()
                .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
                    edge: first_edge,
                    position: _base_position,
                })])
                .await
            {
                Ok(reports) => reports,
                Err(StorageError::WorkingEdgeAdvance { conflict, .. })
                    if matches!(*conflict, WorkingEdgeConflict::BackwardOpen { .. }) =>
                {
                    // Re-add-after-remove in-band: retry ONCE one seq past the
                    // closed window's boundary (bounded, deterministic).
                    let WorkingEdgeConflict::BackwardOpen { latest, .. } = *conflict else {
                        unreachable!("guarded by the matches! above")
                    };
                    let edge = Snapshot::working(next.band(), Snapshot::new(latest).seq() + 1)
                        .map_err(GddToolError::from)
                        .and_then(build)?;
                    self.storage()
                        .advance_working_set(vec![WorkingSetOp::EdgeOpen(WorkingEdgeOpen {
                            edge,
                            position: _base_position,
                        })])
                        .await
                        .map_err(map_working_set_err)?
                }
                Err(e) => return Err(map_working_set_err(e)),
            };
            Ok(GraphEditEdgeOutput {
                from: from.to_string(),
                to: to.to_string(),
                edge_family: edge_family.as_str().to_string(),
                relation_kind: params.relation_kind,
                snapshot: reports[0].new_snapshot.value(),
            })
        }
        .await;
        self.settle_write(guard, session_pin, false, outcome).await
    }

    /// The `remove_edge` leg: closes a WORKING edge row staged this session
    /// (MINT-ONLY lifecycle, D3s-1a). Reads back the OPEN edge (HEAD default
    /// includes open working rows), recomputes its exact
    /// [`edge_content_fingerprint`] CAS anchor from the stored columns, and
    /// closes it. A COMMITTED open edge row is a substrate `CommittedClose` LOUD
    /// reject surfaced as [`GddToolError::WorkingEdge`] — committed removal lands
    /// with promote/reconcile, never faked here.
    async fn run_remove_edge(
        &self,
        params: GraphEditRemoveEdgeParams,
    ) -> Result<GraphEditEdgeOutput, GddToolError> {
        // D4b: resolve the pinned-scope target FIRST, then the authority-bind
        // gate BEFORE trust/scope/graph — a bound spawn closing an edge outside
        // its pinned artifact/branch is refused with nothing touched. Identity
        // presence-gated only (DL-82).
        let (artifact, scope) = resolve_meta_scope(
            params.corpus,
            params.artifact_id.as_deref(),
            params.branch.as_deref(),
        )?;
        // U4 finding 6: hold the SHARED edit guard BEFORE `enforce_write_session`
        // derives the band — a racing commit must not promote N->N+1 between the
        // band read and this write (mirrors `run_graph_edit`, which takes the guard
        // before dispatch). Excluded during a commit's scan->promote window
        // (band-race close), but concurrent edits still race each other's CAS.
        let _edit_guard = self.gdd_edit_guard(&artifact).await;
        // D7/D8: S2 band pin (derived UNDER the guard); the returned guard clears
        // it if this first write is refused/fails below (band-poisoning close).
        let session_pin = self.enforce_write_session(&artifact).await?;
        // Crash-recovery SESSION gate: refuse the first edit against a stranded
        // working band this process never opened (resume|abandon).
        self.guard_fresh_or_adopted_band(&artifact).await?;
        let _base_position = self.session_base_position(&artifact, &session_pin).await?;
        // S1: the trust DECISION runs here; the first-write CAS is deferred to
        // `reserve` just before the advance (so the endpoint/NotFound reads below
        // never leave a pin).
        let plan = self.trust_gate(&params.repo_path, &artifact).await?;
        let edge_family = EdgeFamily::from_token(&params.edge_family).ok_or_else(|| {
            GddToolError::UnknownEdgeFamily {
                token: params.edge_family.clone(),
            }
        })?;
        // Gate the (edge_family, relation_kind) tuple BEFORE any storage read
        // (mirrors add_edge's `Edge::validate`, single-sourced): an invalid
        // tuple must fail loud as the typed [`EdgeError`], never be masked as a
        // downstream `NotFound` when the filter-and-match finds no row.
        edge_family.validate_relation_kind(params.relation_kind.as_deref())?;
        let from = super::search::parse_node_id(params.from.as_str());
        let to = super::search::parse_node_id(params.to.as_str());

        // Read endpoints for kind gating (fail-loud on a missing endpoint).
        let from_node = self.storage().get_node(&scope, &from).await?;
        let to_node = self.storage().get_node(&scope, &to).await?;
        self.scope().check_write(from_node.core.kind.as_str())?;
        self.scope().check_write(to_node.core.kind.as_str())?;

        // Read back the OPEN edge; filter family + relation_kind in-handler
        // (EdgeQuery pins endpoints/scope only).
        let mut stream = self.storage().edges(EdgeQuery {
            scope: Some(scope.clone()),
            kinds: Vec::new(),
            from: Some(from.clone()),
            to: Some(to.clone()),
            snapshot: None,
            axes: None,
        });
        let mut matched: Option<Edge> = None;
        while let Some(row) = stream.next().await {
            let edge = row?;
            if edge.edge_family == edge_family
                && edge.relation_kind.as_deref() == params.relation_kind.as_deref()
            {
                matched = Some(edge);
                break;
            }
        }
        drop(stream);
        let edge = matched.ok_or_else(|| GddToolError::NotFound {
            path: format!("edge {from} -> {to} ({edge_family})"),
        })?;

        // Exact adapter recompute of the close CAS anchor from the stored edge.
        let expected_content_hash = edge_content_fingerprint(
            edge_family,
            edge.relation_kind.as_deref(),
            &edge.algo_provenance,
            edge.confidence,
            edge.confidence_tier,
        );
        let close = WorkingEdgeClose {
            scope: scope.clone(),
            from: from.clone(),
            to: to.clone(),
            edge_family,
            relation_kind: params.relation_kind.clone(),
            expected_snapshot: edge.version.version_start,
            expected_content_hash,
        };
        // S1: RESERVE the trusted-root bind immediately before the advance — a
        // rival artifact loses the CAS and is rejected here, pre-mutation.
        let reservation = self.reserve(plan, &artifact).await?;
        // DL-86: arm the cancellation guard the instant the pin is held.
        let guard =
            ReservationGuard::new(self.trust().cloned(), artifact.clone(), vec![reservation]);
        // S1: route the atomic close through `settle_reservations` — Ok RETAINS the
        // pin (durable TOFU claim; the success path MUST settle, sol r3 finding 2),
        // a rejected (atomic) close RELEASES it (nothing landed).
        let outcome: Result<GraphEditEdgeOutput, GddToolError> = async {
            // DL-86 (finding 5): mark BEFORE the durable await — an abort at the
            // close await AFTER its txn commits must PROMOTE, never RELEASE (the
            // release-after-commit blocker). Normal Err still releases (settle uses
            // `durable_mutation: false` + Err, not this abort-only flag).
            guard.mark_landed();
            let reports = self
                .storage()
                .advance_working_set(vec![WorkingSetOp::EdgeClose(close)])
                .await
                .map_err(map_working_set_err)?;
            Ok(GraphEditEdgeOutput {
                from: from.to_string(),
                to: to.to_string(),
                edge_family: edge_family.as_str().to_string(),
                relation_kind: params.relation_kind,
                snapshot: reports[0].new_snapshot.value(),
            })
        }
        .await;
        self.settle_write(guard, session_pin, false, outcome).await
    }

    /// The `update_metadata` leg: an IN-PLACE working-band advance of an
    /// existing node's `name`/`content` (no new history row, DL-5(c)). The CAS
    /// anchor is derived from the PRE-READ (TOCTOU-close, same posture as
    /// edit_region's fold): `region_hash` for a LOCATED node, its
    /// [`NodeCore::content_fingerprint`] for a locator-less one (the dual-role
    /// contract). A located node ALSO gates its `locator.file_path`. Both-None
    /// params are a typed [`GddToolError::EmptyMetadataUpdate`] reject.
    async fn run_update_metadata(
        &self,
        params: GraphEditUpdateMetadataParams,
    ) -> Result<GraphEditMetaOutput, GddToolError> {
        // D4b: resolve the pinned-scope target FIRST, then the authority-bind
        // gate BEFORE trust/scope/graph — a bound spawn advancing metadata
        // outside its pinned artifact/branch is refused with nothing touched.
        // Identity presence-gated only (DL-82).
        let (artifact, scope) = resolve_meta_scope(
            params.corpus,
            params.artifact_id.as_deref(),
            params.branch.as_deref(),
        )?;
        // U4 finding 6: hold the SHARED edit guard BEFORE `enforce_write_session`
        // derives the band — a racing commit must not promote N->N+1 between the
        // band read and this write (mirrors `run_graph_edit`, which takes the guard
        // before dispatch). Excluded during a commit's scan->promote window
        // (band-race close), but concurrent edits still race each other's CAS.
        let _edit_guard = self.gdd_edit_guard(&artifact).await;
        // D7/D8: S2 band pin (derived UNDER the guard); the returned guard clears
        // it if this first write is refused/fails below (band-poisoning close).
        let session_pin = self.enforce_write_session(&artifact).await?;
        // Crash-recovery SESSION gate: refuse the first edit against a stranded
        // working band this process never opened (resume|abandon).
        self.guard_fresh_or_adopted_band(&artifact).await?;
        let _base_position = self.session_base_position(&artifact, &session_pin).await?;
        // Pure param validation BEFORE the reserve, so an empty update never takes
        // (and leaks) a pre-write CAS reserve.
        if params.name.is_none() && params.content.is_none() {
            return Err(GddToolError::EmptyMetadataUpdate);
        }
        // S1: the trust DECISION for `repo_path` runs here; both endpoints' CAS
        // reserves fire in `reserve` just before the advance (so the get_node/scope
        // reads below never leave a pin).
        let plan = self.trust_gate(&params.repo_path, &artifact).await?;
        let node_id = super::search::parse_node_id(params.node_id.as_str());
        let node = self.storage().get_node(&scope, &node_id).await?;
        self.scope().check_write(node.core.kind.as_str())?;
        // DL-405, DL-408: neither a new name nor the target itself may be an
        // env file.
        for named in params
            .name
            .iter()
            .map(String::as_str)
            .chain([node.core.name.as_str()])
            .chain(node.core.locator.iter().map(|l| l.file_path.as_str()))
        {
            refuse_env_path(named, named)?;
        }

        // A located target ALSO gates its real file path (the :341 idiom); its
        // trust DECISION runs here alongside `repo_path`'s.
        let plan_loc = match node.core.locator.as_ref() {
            Some(loc) => self.trust_gate(loc.file_path.as_str(), &artifact).await?,
            None => TofuPlan::NoBind,
        };

        // Pre-read CAS anchor (dual-role): region_hash located, content
        // fingerprint locator-less.
        let expected_snapshot = node.version.version_start;
        let expected_region_hash = match node.core.locator.as_ref() {
            Some(loc) => loc.region_hash.clone(),
            None => node.core.content_fingerprint(),
        };

        // New state = clone with name/content overwritten; kind/locator/veracity
        // kept; `version` is IGNORED by the adapter (derived).
        let mut new_node = node.clone();
        if let Some(name) = params.name {
            new_node.core.name = name.into();
        }
        if let Some(content) = params.content {
            new_node.core.content = Some(content);
        }
        // S1: RESERVE both binds immediately before the advance — a rival loses the
        // CAS, rejected pre-mutation. A failed SECOND reserve releases the first.
        let reservation = self.reserve(plan, &artifact).await?;
        let reservation_loc = match self.reserve(plan_loc, &artifact).await {
            Ok(r) => r,
            Err(e) => {
                self.release_reservation(&reservation, &artifact).await;
                return Err(e);
            }
        };
        // DL-86: arm the cancellation guard over BOTH held pins (built AFTER both
        // reserves won, so the second-reserve-failure path above still releases
        // the first synchronously).
        let guard = ReservationGuard::new(
            self.trust().cloned(),
            artifact.clone(),
            vec![reservation, reservation_loc],
        );
        // S1: route the atomic advance through `settle_reservations` for BOTH held
        // reserves — Ok RETAINS them (durable TOFU claim; the success path MUST
        // settle, sol r3 finding 2), a rejected (atomic) advance RELEASES both
        // (nothing landed).
        let outcome: Result<GraphEditMetaOutput, GddToolError> = async {
            // DL-86 (finding 5): mark BEFORE the durable await — an abort at the
            // advance await AFTER its txn commits must PROMOTE both pins, never
            // RELEASE them (the release-after-commit blocker). Normal Err still
            // releases (settle uses `durable_mutation: false` + Err).
            guard.mark_landed();
            let reports = self
                .storage()
                .advance_working_set(vec![WorkingSetOp::Advance(WorkingAdvance {
                    node: new_node,
                    expected_snapshot,
                    expected_region_hash,
                })])
                .await
                .map_err(map_working_set_err)?;
            Ok(GraphEditMetaOutput {
                node_id: node_id.to_string(),
                snapshot: reports[0].new_snapshot.value(),
            })
        }
        .await;
        self.settle_write(guard, session_pin, false, outcome).await
    }

    /// The artifact's current COMMITTED band — the version index a whole-file
    /// working leg mints its `working(band, seq)` snapshots WITHIN. Reads the
    /// recorded `latest_version`'s [`Snapshot::band`] (`0` when no artifact row
    /// exists yet — a first-ever whole-file write in tests), NEVER a raw scaled
    /// value: a working seq lives BELOW committed band `band+1`, so it must
    /// anchor on the band index, not `band*SCALE`. Absent-row is `0`, never a
    /// hard error.
    async fn artifact_head_band(&self, artifact: &ArtifactRef) -> Result<i64, GddToolError> {
        match self.storage().get_artifact(artifact).await {
            Ok(m) => Ok(m.latest_version.band()),
            Err(StorageError::ArtifactNotFound(_)) => Ok(0),
            Err(e) => Err(e.into()),
        }
    }

    /// The V7 divergence pre-check a minting leg runs before it touches disk:
    /// [`GddToolError::Exists`] naming `path` when `id` already has an open row.
    ///
    /// Only the typed [`StorageError::NodeNotFound`] reads as "absent". Any other
    /// read failure passes up as itself, because reading it as absent lets the
    /// leg land bytes on disk over an identity the graph may still hold — the
    /// disk/graph split this check exists to prevent.
    async fn refuse_open_identity(
        &self,
        scope: &Scope,
        id: &NodeId,
        path: &str,
    ) -> Result<(), GddToolError> {
        match self.storage().get_node(scope, id).await {
            Ok(_) => Err(GddToolError::Exists {
                path: path.to_owned(),
            }),
            Err(StorageError::NodeNotFound { .. }) => Ok(()),
            Err(other) => Err(GddToolError::Storage(other)),
        }
    }

    /// The next WORKING snapshot a whole-file close/insert leg lands at:
    /// `working(band, seq)` in the artifact's current committed `band`, with
    /// `seq` one past the highest working sub-seq CONSUMED in `band` by either
    /// source (`1` when none is). Strictly forward of every touched row yet
    /// BELOW committed band `band+1` — a mid-session WORKING mutation, never a
    /// committed mint (DL-9/DL-11); `hylla_gdd_commit` promotes the band later.
    ///
    /// The band is CLAMPED to `>= 1` (DL-70 ruling 6 + DL-69 ruling 1): working
    /// bands start at N=1, so a fresh / band-0 corpus (`artifact_head_band == 0`,
    /// no committed ingest yet) mints `working(1, seq)`, never `working(0, seq)`
    /// — a `working(0, seq)` value (1..SCALE-1) is now LEGACY-COMMITTED content
    /// the single-source `is_gdd_working_band` predicate treats as committed, so
    /// the storage Open leg would typed-reject it (`NonWorkingOpenSnapshot`). An
    /// already-ingested artifact (head band `N >= 1`) is unaffected: `max(N, 1)
    /// == N`, so create/move/edit-after-ingest keep minting `working(N, seq)` in
    /// the committed head band (NOT `N+1` — a working edit lives WITHIN the
    /// current committed band; `promote_working` re-stamps it to `(N+1)*SCALE`
    /// at commit).
    /// Seq exhaustion (`seq >= SCALE`) fails LOUD through [`Snapshot::working`]'s
    /// range guard, never wraps.
    ///
    /// TWO consumed-seq sources, because `apply()`'s upsert guard only sees the
    /// single OPEN row per identity (apply.rs `close_open_node_window`) — a
    /// whole-file leg must additionally consult CLOSED history to avoid V2b-F1:
    /// - `nodes`: the OPEN rows this leg closes/relocates. An open row's
    ///   `version_start` IS its identity's max consumed seq (the open row is
    ///   always the latest row for its identity), so no closed-history read is
    ///   needed for these.
    /// - `fresh_ids`: identities being (re)OPENED at a path (a create, or a
    ///   move destination). These have NO open row but MAY carry CLOSED
    ///   history (a prior create→delete on the same path); [`Storage`]'s
    ///   `max_working_seq_in_band` reports the max seq those closed rows
    ///   already occupy so the fresh open lands strictly ABOVE them — never
    ///   overlapping a closed delete window nor resurrecting it through the
    ///   `ON CONFLICT(...,version_start)` upsert.
    ///
    /// F3: an OPEN `node` whose band is AHEAD of `band` is a
    /// [`GddToolError::BandAhead`] fail-loud reject, not the old silent
    /// `filter(band == head)` drop (which could omit a row from the max and
    /// mint a colliding seq). Bands strictly BELOW head are stale history and
    /// contribute nothing to the current band's seq.
    ///
    /// [`Storage`]: hylla_storage::Storage
    async fn next_working(
        &self,
        artifact: &ArtifactRef,
        scope: &Scope,
        nodes: &[Node],
        fresh_ids: &[NodeId],
    ) -> Result<Snapshot, GddToolError> {
        // Clamp to band >= 1 (DL-70 r6): a fresh/band-0 corpus mints working(1,
        // seq); an ingested artifact's head band N (>= 1) is unchanged.
        let band = self.artifact_head_band(artifact).await?.max(1);
        let mut max_seq = 0;
        for n in nodes {
            let s = n.version.version_start;
            if s.band() > band {
                return Err(GddToolError::BandAhead {
                    id: n.core.id.clone(),
                    node_band: s.band(),
                    head_band: band,
                });
            }
            if s.band() == band {
                max_seq = max_seq.max(s.seq());
            }
        }
        for id in fresh_ids {
            if let Some(seq) = self
                .storage()
                .max_working_seq_in_band(scope, id, band)
                .await?
            {
                max_seq = max_seq.max(seq);
            }
        }
        Ok(Snapshot::working(band, max_seq + 1)?)
    }

    /// Every open (HEAD) node under `path` in `scope`, cursor-drained — the
    /// whole-file legs close/relocate them as a set.
    async fn open_nodes_at(&self, scope: &Scope, path: &str) -> Result<Vec<Node>, GddToolError> {
        let mut out = Vec::new();
        let mut stream = self.storage().nodes(NodeQuery {
            scope: Some(scope.clone()),
            file_path: Some(Utf8PathBuf::from(path)),
            ..Default::default()
        });
        while let Some(row) = stream.next().await {
            out.push(row?);
        }
        Ok(out)
    }

    /// DL-1/DL-10/DL-12 trust gate: REFUSES a GDD leg whose target filesystem
    /// path is not explicitly `Trusted`, BEFORE any coordinator/disk mutation.
    ///
    /// Order is load-bearing: `fs::canonicalize` FIRST (resolving symlinks +
    /// `..` to the real existing path), THEN [`TrustGate::binding`](crate::TrustGate::binding). The trust
    /// table matches purely LEXICALLY (A4), so a raw `/trusted/link/evil.go`
    /// where `link` symlinks outside the tree would lexically resolve
    /// `Trusted`; canonicalizing first collapses that escape. A not-yet-existing
    /// leaf (create / move-destination) anchors on its existing PARENT so the
    /// prefix's symlinks are still resolved ([`canonicalize_for_trust`]).
    ///
    /// `Unknown` (no recorded consent) AND `Denied` BOTH refuse with the typed
    /// [`McpError::UntrustedRepo`] (`trust_required` wire tag) — a headless
    /// Hylla-spawned agent has no TTY and can never self-grant. An ABSENT gate
    /// (`self.trust() == None`) is treated as `Unknown`: GDD fails CLOSED until
    /// a trust store is wired, never open.
    ///
    /// TARGET-BINDING (D4c, AF22/sol MAJOR-3 fix; S1 reserve-before-write): a
    /// `Trusted` decision is NOT sufficient on its own — the trusted ROOT is bound
    /// to a single `artifact_id` (branch OUT of the key, DL-82), and `artifact`
    /// (the leg's resolved target) MUST match it. Trusted sub-cases:
    /// - bound to a DIFFERENT artifact → refuse with
    ///   [`GddToolError::TrustBindingMismatch`] naming BOTH (a trusted
    ///   `repo_path` can no longer write another artifact's rows);
    /// - UNBOUND or bound to `artifact.artifact_id` → `Ok(Reservable{root,target})`:
    ///   the DECISION passes, and the F2 refcounted acquire (bind-if-null OR
    ///   same-artifact refcount bump) is DEFERRED to [`HyllaServer::reserve`] just
    ///   before the write (S1). Routing the already-bound-to-me case through
    ///   `reserve` too is load-bearing: a concurrent same-artifact leg must HOLD a
    ///   ref so a co-holder's release cannot strand it (sol r2 finding-2). The
    ///   gate itself takes NO reserve, so a leg failing on a read/validation
    ///   between here and the write never leaves a pin.
    /// - CORPUS SENTINEL (`__corpus__@concepts`, F3(c)): EXEMPT from binding — a
    ///   `corpus:true` leg trust-gates the `repo_path` (decision enforced) but
    ///   neither BINDS nor MATCHES the per-artifact binding, else corpus +
    ///   real-artifact edits under ONE root would be mutually exclusive. Any
    ///   `Trusted` decision passes with `Ok(CorpusRecheck)` (a write-time
    ///   DECISION-only recheck, binding ignored — so a gate->write-window revoke
    ///   still rejects).
    async fn trust_gate(
        &self,
        path: &str,
        artifact: &ArtifactRef,
    ) -> Result<TofuPlan, GddToolError> {
        let canonical = canonicalize_for_trust(path)?;
        let requested = artifact.artifact_id.as_str();
        // ABSENT gate = fail-closed (`Unknown`); a wired gate answers the binding.
        let Some(gate) = self.trust() else {
            return Err(GddToolError::Scope(McpError::UntrustedRepo {
                path: canonical.into_string(),
                reason: Untrusted::NoTrustStore,
            }));
        };
        // F3(c): corpus sentinel is binding-exempt (single-sourced vs the U2 ns).
        let is_corpus = artifact == &corpus_concept_namespace();
        match gate.binding(&canonical).await? {
            // Corpus: any Trusted decision passes, bound or NOT, never binds — it is
            // binding-EXEMPT, so `reserve` must NOT re-check its artifact binding
            // (a root bound to a real artifact still accepts a corpus write). But it
            // STILL owes an F4 DECISION-only recheck at write time (a revoke in the
            // gate->write window must reject) — `CorpusRecheck` carries the root so
            // `reserve` re-reads the decision while IGNORING the binding.
            TrustBinding::Trusted { .. } if is_corpus => Ok(TofuPlan::CorpusRecheck(canonical)),
            // Bound to a DIFFERENT artifact → rival lockout, refuse up front.
            TrustBinding::Trusted {
                root,
                bound_artifact: Some(bound),
            } if bound != requested => Err(GddToolError::TrustBindingMismatch {
                root: root.into_string(),
                bound_artifact: bound,
                requested_artifact: requested.to_string(),
            }),
            // Trusted AND (unbound OR bound to THIS artifact) → plan a refcounted
            // acquire; the F2 acquire (bind-if-null / bump-if-same) fires in
            // `reserve` just before the write (S1). Routing the already-bound-to-me
            // case through `reserve` too is load-bearing: a concurrent same-artifact
            // leg must HOLD a ref so a co-holder's release cannot strand it.
            TrustBinding::Trusted { root, .. } => Ok(TofuPlan::Reservable {
                root,
                target: canonical,
            }),
            TrustBinding::Denied => Err(GddToolError::Scope(McpError::UntrustedRepo {
                path: canonical.into_string(),
                reason: Untrusted::Denied,
            })),
            // No decision yet: ask the owner. The artifact's checkout is what
            // gets asked about when the target lies in it, so one answer covers
            // every file an agent edits there.
            TrustBinding::Unknown => {
                let root = gate
                    .artifact_root(artifact.artifact_id.as_str(), artifact.branch.as_str())
                    .await?
                    .filter(|root| canonical.starts_with(root));
                gate.request(root.as_deref().unwrap_or(&canonical)).await?;
                Err(GddToolError::Scope(McpError::UntrustedRepo {
                    path: canonical.into_string(),
                    reason: Untrusted::Asked,
                }))
            }
        }
    }

    /// L2 (DL-40 · DL-60 fork 8) LSP gate over the THREE-way refusal matrix:
    /// `docs` = **exempt** · `config` grammars = grammar-**only** (exempt) ·
    /// `code` grammars = grammar **+ LSP** (gated). Refuses a CODE-language GDD
    /// write leg whose language has NO server in the BYO L1 registry — placed
    /// AFTER [`Self::trust_gate`] and BEFORE any reserve/
    /// disk/graph mutation, so a refusal leaves nothing pinned (the trust gate
    /// itself takes no reserve).
    ///
    /// DOC + CONFIG TARGETS ARE EXEMPT ([`grammar_class`] ≠ [`GrammarClass::Code`]):
    /// prose whole-file (`Markdown`/`Text` — `.txt`, `LICENSE`, `.env.example`,
    /// `Dockerfile`, `Cargo.lock`, unregistered extensions) AND data/build-manifest
    /// grammars (`Json`/`Yaml`/`Toml`/`Xml`/`Makefile`) parse+edit through bage with
    /// NO language server, so they PASS unconditionally. LSP-gating config grammars
    /// would refuse every `Cargo.toml`/`*.yml`/`*.json`/`Makefile` write on a
    /// machine with no registered server (Makefile has no mainstream LSP at all —
    /// un-editable forever); config edits ride bage's structural parse instead
    /// (DL-60 fork 8, the BLOCKER this split fixes). G12 dogfood depends on plain +
    /// config files being writable.
    ///
    /// CODE TARGETS require a DECLARED server: a code language with no
    /// [`hylla_settings::SettingsDb::lsp_get`] row refuses LOUD with
    /// [`McpError::LspUnavailable`] (wire tag `lsp-unavailable`). Startup seeds
    /// editable defaults for the shipped languages, so the refusal is reachable
    /// only for an unshipped language or a user-removed row. A driver failure on
    /// the lookup propagates as [`GddToolError::Trust`] — an unverifiable registry
    /// answer is never coerced to "registered". An ABSENT trust gate cannot be
    /// reached here (a wired gate is what let `trust_gate` return `Ok`); the
    /// defensive arm still refuses rather than silently proceed with no registry.
    ///
    /// THE BAR IS THE ROW, NOT A RUNNING SERVER — and it is DELIBERATELY WEAKER
    /// than the one ingest applies. A row proves a language was declared; it
    /// proves nothing about the executable existing, spawning, or serving, so a
    /// declared-but-uninstalled server passes here and the edit lands.
    /// `crates/hylla-cli/tests/lsp_gate_lifts_e2e.rs` locks exactly that: it
    /// declares `jdtls`, which need not be on the machine, and the write lands.
    /// A GDD write leg consumes NO server — bage's structural parse does the
    /// edit — so a spawn probe here would refuse writes that work, and would pay
    /// a subprocess on every leg. Ingest takes the STRONGER bar because its
    /// cross-file edges come out of a running server: hylla-ingest's `detect`
    /// proves runnability by SPAWNING each declared candidate. Do not read a
    /// passing gate as "the stack can format/lint/serve this language".
    ///
    /// SCOPE (DL-60 fork 8 ratification): the gate fires ONLY on CONTENT-LANDING
    /// code legs — `edit_region`, `create_file`, and a `move_file` DESTINATION.
    /// REMOVAL legs (`delete_file`, `move_file` SOURCE) are NOT gated: removing
    /// bytes / vacating a path makes no structural claim and needs no server, so
    /// the ruled "every write leg → lsp_gate" reads as "every code-
    /// EDITING leg" — a delete of code whose LSP is unregistered still succeeds.
    ///
    /// The grammar-load-failure half of the ratified gate is DROPPED (no reachable
    /// trigger against bage's static grammar registry — see the note above
    /// [`file_node_kind`]).
    async fn lsp_gate(&self, path: &str) -> Result<(), GddToolError> {
        // Doc + config grammars need no server → exempt; only CODE grammars gate.
        if grammar_class(path) != GrammarClass::Code {
            return Ok(());
        }
        let language = Lang::for_path(path).name();
        let refuse = || {
            GddToolError::Scope(McpError::LspUnavailable {
                path: path.to_string(),
                language: language.to_string(),
            })
        };
        // Defensive: `lsp_gate` runs only after a PASSING `trust_gate`, which
        // fail-closes when the trust gate is absent — so `self.trust()` is `Some`
        // on every real path. With no registry to consult we refuse (fail-closed),
        // never silently proceed.
        let Some(gate) = self.trust() else {
            return Err(refuse());
        };
        match gate.lsp_registered(language).await {
            Ok(()) => Ok(()),
            Err(hylla_settings::SettingsError::LspNotRegistered { .. }) => Err(refuse()),
            // Any other settings failure is unverifiable → fail LOUD, never coerce.
            Err(e) => Err(GddToolError::Trust(e)),
        }
    }

    /// S1/F2 — executes a planned first-write RESERVE immediately BEFORE a leg's
    /// write. A [`TofuPlan::Reservable`] root is CAS-acquired
    /// ([`TrustGate::acquire_first_write`](crate::TrustGate::acquire_first_write)): binding a still-unbound root OR
    /// bumping the refcount for a same-artifact co-holder both yield
    /// [`TofuReservation::Held`] (settled on the leg's completion). A RIVAL
    /// lockout (root pinned to a different artifact) rejects LOUD PRE-mutation
    /// ([`GddToolError::TrustBindingMismatch`]); a revoked/denied root rejects
    /// [`McpError::UntrustedRepo`] — both the S1 committed-loser-mutation fix.
    /// After acquiring, the TARGET's effective decision is re-checked (F1/F4: a
    /// subtree deny / revoke / deeper unbound row landing in the gate->reserve
    /// window); a reject RELEASES the just-won pin first (zero residue — `reserve`
    /// returning `Err` bypasses `settle_reservations`). [`TofuPlan::NoBind`]
    /// (locator-less) is a no-op; [`TofuPlan::CorpusRecheck`] takes no ref but
    /// still re-checks the write-time DECISION (F4).
    async fn reserve(
        &self,
        plan: TofuPlan,
        artifact: &ArtifactRef,
    ) -> Result<TofuReservation, GddToolError> {
        let requested = artifact.artifact_id.as_str();
        match plan {
            // Locator-less no-op target: nothing to reserve.
            TofuPlan::NoBind => Ok(TofuReservation::Nothing),
            // Corpus sentinel: DECISION-only recheck (binding IGNORED — the root may
            // be bound to a real artifact yet still accept a corpus write), so a
            // gate->write-window revoke/deny still rejects (F4) without breaking the
            // binding exemption. No refcount is taken.
            TofuPlan::CorpusRecheck(target) => {
                let Some(gate) = self.trust() else {
                    return Ok(TofuReservation::Nothing);
                };
                self.recheck_corpus_decision(gate, &target).await
            }
            // `Reservable` is returned only when trust_gate saw a wired gate.
            TofuPlan::Reservable { root, target } => {
                let Some(gate) = self.trust() else {
                    return Ok(TofuReservation::Nothing);
                };
                match gate.acquire_first_write(&root, requested).await {
                    Ok(_acquired) => {
                        // We HOLD a ref on `root` (F2: bind-if-null or same-artifact
                        // bump — a co-holder now keeps the binding alive). F1/F4:
                        // authority is owed for the actual write TARGET, so recheck
                        // its EFFECTIVE decision (deepest-ancestor resolve). On any
                        // reject, RELEASE the just-won pin FIRST then surface LOUD.
                        match self.recheck_write_decision(gate, &target, requested).await {
                            // A deeper trusted-unbound row became the target's
                            // effective root in the window; the recheck acquired IT.
                            // The shallower `root` pin is redundant for the target's
                            // authority — release it, hold the deeper one.
                            Ok(TofuReservation::Held(deeper)) => {
                                self.release_reservation(&TofuReservation::Held(root), artifact)
                                    .await;
                                Ok(TofuReservation::Held(deeper))
                            }
                            Ok(_) => Ok(TofuReservation::Held(root)),
                            Err(e) => {
                                self.release_reservation(&TofuReservation::Held(root), artifact)
                                    .await;
                                Err(e)
                            }
                        }
                    }
                    // Lost the acquire CAS. `bound: Some(other)` = a rival pinned the
                    // root → mismatch. `bound: None` = the root is no longer trusted
                    // for us (revoked/denied in the window) → read the effective
                    // TARGET decision to report Denied vs Unknown. Either way, refuse
                    // PRE-mutation (no pin held — nothing to release).
                    Err(hylla_settings::SettingsError::TrustReserveLost {
                        root: lost_root,
                        bound,
                        ..
                    }) => match bound {
                        // A GENUINE rival: a DIFFERENT artifact holds the pin.
                        Some(other) if other != requested => {
                            Err(GddToolError::TrustBindingMismatch {
                                root: lost_root,
                                bound_artifact: other,
                                requested_artifact: requested.to_string(),
                            })
                        }
                        // `None`, OR a self-rival `Some(requested)` — the latter is a
                        // transient-churn artifact the settings-layer retry now
                        // absorbs (never a real mismatch of A against A). Neither is a
                        // rival: re-read the effective TARGET decision to report
                        // Denied vs Unknown.
                        _ => {
                            let reason = match gate.binding(&target).await? {
                                TrustBinding::Denied => Untrusted::Denied,
                                _ => Untrusted::LostDuringCall,
                            };
                            Err(GddToolError::Scope(McpError::UntrustedRepo {
                                path: target.into_string(),
                                reason,
                            }))
                        }
                    },
                    Err(e) => Err(e.into()),
                }
            }
        }
    }

    /// F4/F1 write-time trust-DECISION re-check on the canonical write TARGET,
    /// run AFTER a [`Self::reserve`] acquire pinned the ancestor `root`: re-reads
    /// the TARGET's EFFECTIVE binding (deepest-ancestor resolve, so a subtree deny
    /// beats the matched root) and maps it to a [`TofuReservation`] or a LOUD
    /// reject, so a concurrent revoke/deny/rebind/subtree-deny in the
    /// gate->write window is refused:
    /// - claimable by us (UNBOUND, or already bound to THIS artifact) → RE-ACQUIRE
    ///   the EFFECTIVE root and return [`TofuReservation::Held`] for it — the pin
    ///   the caller took (the ancestor `root` from the plan) may be SHALLOWER than
    ///   the target's effective root when a subtree row landed in the window (sol
    ///   r3 finding 3): a same-artifact co-holder of that deeper row could release
    ///   it, letting a rival bind it while the caller mutates the target under the
    ///   rival's binding. Re-acquiring the effective root (bind-if-null OR
    ///   same-artifact bump) holds a ref on the ACTUAL authority; `reserve` then
    ///   releases the shadowed ancestor pin. A rival/revoke on the re-acquire
    ///   rejects LOUD;
    /// - bound to a DIFFERENT artifact → [`GddToolError::TrustBindingMismatch`];
    /// - `Denied`/`Unknown` → [`McpError::UntrustedRepo`] (the revoke/subtree-deny
    ///   landed — never silently proceed onto a now-untrusted target).
    async fn recheck_write_decision(
        &self,
        gate: &crate::TrustGate,
        path: &Utf8Path,
        requested: &str,
    ) -> Result<TofuReservation, GddToolError> {
        match gate.binding(path).await? {
            // Effective root is UNBOUND, or already bound to THIS artifact. Hold a
            // ref on THAT root regardless of whether it equals the ancestor the
            // caller already pinned — a DEEPER same-artifact-bound row could be
            // released by its co-holder, so the caller must not proceed holding
            // only the shadowed ancestor (finding 3, generalizing F2 point-5 from
            // the unbound case to the same-artifact-bound case). `reserve` releases
            // the ancestor pin when the effective root differs. (Two unguarded
            // arms, not one guarded arm, so the match stays exhaustive.)
            TrustBinding::Trusted {
                root,
                bound_artifact: None,
            } => {
                self.reacquire_effective_root(gate, root, path, requested)
                    .await
            }
            TrustBinding::Trusted {
                root,
                bound_artifact: Some(bound),
            } if bound == requested => {
                self.reacquire_effective_root(gate, root, path, requested)
                    .await
            }
            TrustBinding::Trusted {
                root,
                bound_artifact: Some(bound),
            } => Err(GddToolError::TrustBindingMismatch {
                root: root.into_string(),
                bound_artifact: bound,
                requested_artifact: requested.to_string(),
            }),
            TrustBinding::Denied => Err(GddToolError::Scope(McpError::UntrustedRepo {
                path: path.to_string(),
                reason: Untrusted::Denied,
            })),
            TrustBinding::Unknown => Err(GddToolError::Scope(McpError::UntrustedRepo {
                path: path.to_string(),
                reason: Untrusted::LostDuringCall,
            })),
        }
    }

    /// Re-acquires the target's EFFECTIVE trusted `root` during a write-time
    /// recheck (sol r3 finding 3): binds-if-null OR same-artifact-bumps the
    /// refcount, returning [`TofuReservation::Held`] for that root so the caller
    /// pins the ACTUAL authority (not merely a shadowed ancestor). A GENUINE rival
    /// (a DIFFERENT artifact won the row) is a [`GddToolError::TrustBindingMismatch`];
    /// a self-rival `Some(requested)` or a lost-trust `None` maps to the Unknown
    /// [`McpError::UntrustedRepo`] (the settings retry absorbs transient churn,
    /// never a real A-vs-A mismatch). Shared by the unbound and same-artifact-bound
    /// recheck arms so both hold a ref on the effective root identically.
    async fn reacquire_effective_root(
        &self,
        gate: &crate::TrustGate,
        root: Utf8PathBuf,
        path: &Utf8Path,
        requested: &str,
    ) -> Result<TofuReservation, GddToolError> {
        match gate.acquire_first_write(&root, requested).await {
            Ok(_) => Ok(TofuReservation::Held(root)),
            Err(hylla_settings::SettingsError::TrustReserveLost {
                root: lost_root,
                bound: Some(other),
                ..
            }) if other != requested => Err(GddToolError::TrustBindingMismatch {
                root: lost_root,
                bound_artifact: other,
                requested_artifact: requested.to_string(),
            }),
            Err(hylla_settings::SettingsError::TrustReserveLost { .. }) => {
                Err(GddToolError::Scope(McpError::UntrustedRepo {
                    path: path.to_string(),
                    reason: Untrusted::LostDuringCall,
                }))
            }
            Err(e) => Err(e.into()),
        }
    }

    /// F4 corpus DECISION-only re-check: the corpus sentinel is binding-EXEMPT, so
    /// a write-time recheck honours a revoke/deny landing in the gate->write window
    /// WITHOUT consulting the per-artifact binding (which may point at a real
    /// artifact under the same trusted root — that must still accept a corpus
    /// write). Any `Trusted` decision — bound to anyone or not — passes with
    /// [`TofuReservation::Nothing`] (corpus never takes a reserve); `Denied`/`Unknown`
    /// (the revoke landed) rejects LOUD, never silently proceeding onto a now-
    /// untrusted root.
    async fn recheck_corpus_decision(
        &self,
        gate: &crate::TrustGate,
        target: &Utf8Path,
    ) -> Result<TofuReservation, GddToolError> {
        match gate.binding(target).await? {
            TrustBinding::Trusted { .. } => Ok(TofuReservation::Nothing),
            TrustBinding::Denied => Err(GddToolError::Scope(McpError::UntrustedRepo {
                path: target.as_str().to_string(),
                reason: Untrusted::Denied,
            })),
            TrustBinding::Unknown => Err(GddToolError::Scope(McpError::UntrustedRepo {
                path: target.as_str().to_string(),
                reason: Untrusted::LostDuringCall,
            })),
        }
    }

    /// F2 — RELEASES a HELD in-flight reserve after a PRE-durable-mutation failure
    /// (best-effort): decrements the root's refcount for OUR artifact
    /// ([`TrustGate::release_write`](crate::TrustGate::release_write)), unbinding ONLY when the count hits 0 on a
    /// non-durable root — a co-holder keeps the binding alive. A
    /// [`TofuReservation::Nothing`] is a no-op. Best-effort by design: any driver
    /// error (incl. a fail-loud `TrustReleaseNotHeld` on a double-release) is
    /// DELIBERATELY swallowed — the leg's own error already propagates and the
    /// residue (a self-pin / stale ref) is benign + reconcilable via explicit
    /// `trust_bind`, so surfacing it would only mask the real failure.
    async fn release_reservation(&self, reservation: &TofuReservation, artifact: &ArtifactRef) {
        let TofuReservation::Held(root) = reservation else {
            return;
        };
        let Some(gate) = self.trust() else {
            return;
        };
        // Swallow: best-effort residue cleanup on an already-failing path (see doc).
        let _ = gate
            .release_write(root, artifact.artifact_id.as_str())
            .await;
    }

    /// F2 — PROMOTES a HELD reserve to the PERMANENT TOFU pin after a leg
    /// DURABLY mutated (or SUCCEEDED) under the root: marks the binding durable +
    /// consumes this leg's in-flight ref ([`TrustGate::settle_durable`](crate::TrustGate::settle_durable)), so the
    /// refcount returns cleanly to 0 while the binding stays permanent. A
    /// [`TofuReservation::Nothing`] (or a wired-gate-less server) is a no-op `Ok`.
    ///
    /// NOT best-effort (sol r3 finding 4 — reversed the old swallow): establishing
    /// durability is a correctness step. A driver error is RETURNED so
    /// [`Self::settle_reservations`] can surface it LOUD on a success path (where
    /// it is the only signal the pin never became durable). The mutation itself is
    /// already durable and the binding is retained regardless (`reserve_refs > 0`
    /// blocks the unbind guard; no boot auto-reap).
    ///
    /// # Errors
    /// The [`TrustGate::settle_durable`](crate::TrustGate::settle_durable) driver failure (incl. a fail-loud
    /// `TrustReleaseNotHeld` on a double-settle).
    async fn settle_durable_reservation(
        &self,
        reservation: &TofuReservation,
        artifact: &ArtifactRef,
    ) -> Result<(), hylla_settings::SettingsError> {
        let TofuReservation::Held(root) = reservation else {
            return Ok(());
        };
        let Some(gate) = self.trust() else {
            return Ok(());
        };
        gate.settle_durable(root, artifact.artifact_id.as_str())
            .await
    }

    /// Terminal settle for a WRITE leg: settles BOTH the trust reserve
    /// ([`Self::settle_reservations`]) AND the S2 session-identity band pin
    /// ([`SessionPinGuard`]) under the SAME retain decision, so the two pins that
    /// a write leg holds release/retain in lockstep. `retain` is computed from the
    /// leg outcome exactly as `settle_reservations` computes its own
    /// (`Ok` OR durable OR a landed git write) — a refused/failed first write that
    /// landed nothing CLEARS the session pin (band-poisoning close), a landed one
    /// KEEPS it for the session's open rows.
    async fn settle_write<T>(
        &self,
        guard: ReservationGuard,
        session_pin: SessionPinGuard,
        durable_mutation: bool,
        outcome: Result<T, GddToolError>,
    ) -> Result<T, GddToolError> {
        let retain = match &outcome {
            Ok(_) => true,
            Err(err) => durable_mutation || err.landed_git_write(),
        };
        let settled = self
            .settle_reservations(guard, durable_mutation, outcome)
            .await;
        session_pin.settle(retain).await;
        settled
    }

    /// F2/S1 — the UNIFIED post-reserve settle: routes EVERY held reserve to its
    /// terminal state based on the leg's outcome, then returns it unchanged.
    /// - RETAIN (→ [`Self::settle_durable_reservation`], permanent TOFU pin) when
    ///   the leg SUCCEEDED, OR failed AFTER a durable mutation landed under the
    ///   root — either discriminator says the artifact demonstrably wrote:
    ///   - `landed_git_write` ([`GddToolError::PromoteAfterCommit`]): the git
    ///     commit ALREADY landed (HEAD advanced); releasing would let a RIVAL
    ///     build on our orphan commit;
    ///   - `durable_mutation` (positional, sol r2 F3): bage ALREADY wrote file
    ///     bytes then a POST-write step failed — the error type is a generic
    ///     `Session`/`Storage`, NOT `PromoteAfterCommit`, so it is reported
    ///     POSITIONALLY.
    /// - RELEASE (→ [`Self::release_reservation`], decrement / maybe-unbind) ONLY
    ///   on a genuinely PRE-mutation failure (read drain, drift gate, reserve
    ///   loss, apply_edit prepare/commit reject — nothing hit disk or git yet).
    ///
    /// RELEASE stays best-effort (the leg is already failing; the decrement is
    /// residue cleanup). RETAIN's durable settle is NOT (sol r3 finding 4): on a
    /// SUCCESS path a settle failure is the ONLY signal durability was not marked,
    /// so it is surfaced as [`GddToolError::DurableSettleFailed`] (the mutation is
    /// durable; the binding is retained because `reserve_refs > 0` blocks unbind).
    /// On an already-FAILING leg the settle error is secondary — the leg's own
    /// error propagates and the `> 0` ref still protects the binding, but the settle
    /// failure is NOT swallowed: it is emitted as a structured `tracing::error`
    /// (sol r4 finding 1) so a stuck `reserve_refs > 0, bound_durable = 0` root is
    /// diagnosable. Wrapping a leg's whole body in one `async {…}` and routing its
    /// `Result` here makes every path — read OR write — settle identically.
    ///
    /// DL-86 U3: takes the leg's [`ReservationGuard`] by value and DISARMS it at
    /// entry (before any await) — the guard's Drop only fires if this settle is
    /// never reached (an rmcp future abort in the guard-construction->settle
    /// window). The held reserves are read back from the guard (its single-owner
    /// invariant), so the guard drops as a no-op at return.
    ///
    /// RESIDUAL (finding 6, AF DropGuard-6): disarm-at-entry deliberately trades
    /// abort-mid-settle coverage for double-settle safety — an abort parked in the
    /// per-reserve `settle_durable`/`release` awaits BELOW skips the remaining
    /// terminal steps with the guard already disarmed, so those pins are NOT
    /// re-cleaned. Re-arming (disarm at exit) would instead risk a
    /// `TrustReleaseNotHeld` DOUBLE-settle (partial settle await + Drop re-run), so
    /// disarm-first is the safer default. The residue is crash-equivalent +
    /// conservative-safe (`reserve_refs > 0` keeps rivals out); closing it belongs
    /// with the reserve-window redesign (see [`ReservationGuard`] COVERAGE).
    async fn settle_reservations<T>(
        &self,
        guard: ReservationGuard,
        durable_mutation: bool,
        outcome: Result<T, GddToolError>,
    ) -> Result<T, GddToolError> {
        guard.disarm();
        let artifact = guard.artifact();
        let reservations = guard.reservations();
        let retain = match &outcome {
            Ok(_) => true,
            Err(err) => durable_mutation || err.landed_git_write(),
        };
        // sol r3 re-QA (finding 6): a multi-reservation leg (`move_file` from+to,
        // `update_metadata` repo+locator) must ATTEMPT EVERY reservation's durable
        // settle — an early return on the FIRST failure left the SECOND root
        // `reserve_refs > 0, bound_durable = 0` though the mutation landed under it
        // too, and a later `trust repair` would unbind it and hand it to a rival.
        // So the loop settles ALL, keeping only the FIRST settle failure to surface
        // LOUD after the whole set is processed.
        let mut settle_err: Option<GddToolError> = None;
        for reservation in reservations {
            if retain {
                // Success path (`outcome.is_ok()`): the mutation landed but
                // durability was NOT marked — surface LOUD (never a
                // silently-non-durable pin a later release could unbind); `T` is
                // discarded, the typed error carries `mutation_landed`.
                //
                // sol r4 finding 1: on an already-FAILING leg the settle error is
                // SECONDARY (the leg's own error stays primary — it is the actionable
                // fault, and the retained `reserve_refs > 0` still protects the binding
                // from a rival unbind), but it must NOT VANISH. The old `&& outcome.is_ok()`
                // guard dropped it with zero trace, leaving a root `reserve_refs > 0,
                // bound_durable = 0` with no operator signal. So EVERY settle failure is
                // now observable: promoted to the primary typed error on a success leg,
                // else emitted as a structured `tracing::error` (root + artifact + source)
                // BEFORE the leg's own error propagates.
                if let Err(e) = self.settle_durable_reservation(reservation, artifact).await {
                    let root = match reservation {
                        TofuReservation::Held(r) => r.to_string(),
                        TofuReservation::Nothing => String::new(),
                    };
                    if outcome.is_ok() && settle_err.is_none() {
                        settle_err = Some(GddToolError::DurableSettleFailed { root, source: e });
                    } else {
                        tracing::error!(
                            root = %root,
                            artifact_id = %artifact.artifact_id,
                            branch = %artifact.branch,
                            source = %e,
                            "durable trust settle failed AFTER the mutation landed on an \
                             already-failing leg (mutation is durable; binding retained via \
                             reserve_refs > 0 — do NOT run `hylla trust repair`); the leg's \
                             own error stays primary"
                        );
                    }
                }
            } else {
                self.release_reservation(reservation, artifact).await;
            }
        }
        if let Some(e) = settle_err {
            return Err(e);
        }
        outcome
    }

    /// The per-`(artifact_id, branch)` edit-vs-exclusive-operation RwLock
    /// ([`crate::HyllaServer::gdd_write_locks`]), lazily created. The outer map
    /// lock is a tiny sync section (entry lookup only); a poisoned map recovers
    /// its inner value (map ops never panic, so poison carries no broken
    /// invariant).
    fn gdd_write_lock(&self, artifact: &ArtifactRef) -> std::sync::Arc<tokio::sync::RwLock<()>> {
        let key = format!("{}\u{0}{}", artifact.artifact_id, artifact.branch);
        let mut map = self
            .gdd_write_locks
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        map.entry(key).or_default().clone()
    }

    /// SHARED edit guard: ordinary mutating GDD legs hold this for their whole
    /// bodies. Concurrent edits share it (still racing each other's region_hash /
    /// working-band CAS), but delete, commit, resume, and abandon take the
    /// EXCLUSIVE side and drain + exclude them.
    async fn gdd_edit_guard(
        &self,
        artifact: &ArtifactRef,
    ) -> tokio::sync::OwnedRwLockReadGuard<()> {
        self.gdd_write_lock(artifact).read_owned().await
    }

    /// EXCLUSIVE operation guard: delete holds it across graph-close -> unlink;
    /// `run_gdd_commit` across scan -> git -> promote; and resume/abandon across
    /// their band-resolving critical sections. No ordinary shared edit can land
    /// inside any of those asymmetric windows.
    async fn gdd_exclusive_guard(
        &self,
        artifact: &ArtifactRef,
    ) -> tokio::sync::OwnedRwLockWriteGuard<()> {
        self.gdd_write_lock(artifact).write_owned().await
    }

    /// Resolve an existing source tip from exact committed evidence. A metadata
    /// publication keeps its base git coordinate without claiming a new commit.
    async fn publication_source_git_hash(
        &self,
        artifact: &ArtifactRef,
        position: IngestPosition,
    ) -> Result<Option<String>, GddToolError> {
        let head = self.storage().get_artifact(artifact).await?.latest_version;
        let base = self
            .storage()
            .committed_head_position(artifact, head)
            .await?;
        if position.git != base.git {
            return Err(
                StorageError::from(hylla_storage::IngestPositionError::CandidateConflict).into(),
            );
        }
        let Some(ordinal) = base.git else {
            return Ok(None);
        };
        if let hylla_storage::IngestProducerState::Published(prior) =
            self.storage().ingest_producer_state(artifact).await?
            && let hylla_storage::IngestGit::Tip {
                hash,
                ordinal: source,
            } = prior.git
            && source == ordinal
        {
            return Ok(Some(hash));
        }
        for mapping in self.storage().snapshot_versions(artifact).await? {
            if let Some(hash) = mapping.git_hash
                && self
                    .storage()
                    .committed_head_position(artifact, mapping.snapshot)
                    .await?
                    .git
                    == Some(ordinal)
            {
                return Ok(Some(hash));
            }
        }
        Err(
            StorageError::from(hylla_storage::IngestPositionError::MissingRequired(
                "committed source git hash",
            ))
            .into(),
        )
    }

    /// D5b: commits the GDD session's working band. Order (DL-82 ruling 3,
    /// forced by the hash dependency): gix-commit FIRST — the hash the promote
    /// records — THEN [`hylla_storage::Storage::promote_working`], which
    /// re-stamps the band to `committed(N+1)` and records the write-once
    /// hash->ordinal mapping in ONE atomic txn.
    ///
    /// Gate order mirrors every write leg: [`Self::enforce_write_binding`]
    /// (authority) FIRST, then the fail-loud commit-identity check (no gitconfig
    /// default), then [`Self::trust_gate`] (trusted target + TOFU binding), then
    /// [`Self::reserve`] just before the git write. The whole post-reserve body
    /// routes through [`Self::settle_reservations`] so any failure releases the
    /// held pin.
    ///
    /// D5c GRAPH-ONLY (hashless) path: a mode-2-only session leaves open
    /// working-band graph rows but NO file paths, so there is nothing
    /// file-backed to git-commit. It keeps the exact committed source tip in
    /// `source_git_hash`, adds no unique commit mapping, and returns `commit: None`.
    /// The identity gate is KEPT even though no git signature is minted (DL-73
    /// ruling: uniform gate order, one contract — every promote demands a wired
    /// author, hashless or not); trust / authority / band-lock / drift all apply
    /// identically (the drift loop is a no-op over the empty file set).
    ///
    /// Empty session — no open working rows of ANY kind (no file rows AND no
    /// graph-only nodes/edges) — is a LOUD [`GddToolError::NothingToCommit`],
    /// never a phantom empty commit/version; it also makes a DOUBLE full-commit a
    /// no-op reject (the first success commits the rows), while the orphan RETRY
    /// path still has open rows (its promote rolled back) so it proceeds and
    /// reuses the existing commit hash.
    async fn run_gdd_commit(
        &self,
        params: GddCommitParams,
    ) -> Result<GddCommitOutput, GddToolError> {
        let artifact = ArtifactRef::new(&params.artifact_id, &params.branch)?;
        let scope = Scope::Artifact(artifact.clone());

        // D4b authority gate FIRST — a bound spawn committing outside its pinned
        // artifact/branch is refused before anything is read or written. A normal
        // commit MATCHES the session's existing pin (inert guard); the guard only
        // Terminal remedies do not require a base to mint new working rows.
        let session_pin = self.enforce_resolution_session(&artifact).await?;

        let publication_position = params.publication_position.resolve()?;

        // Band-race close (sol MAJOR): hold the EXCLUSIVE operation guard for the
        // WHOLE scan->git->promote critical section, so no concurrent edit can
        // land an open working row in this band between the path scan and
        // `promote_working` (which re-stamps ALL open band rows). Ordinary
        // non-delete edit legs take the SHARED side, so they drain out and stay
        // excluded here; delete queues on this same EXCLUSIVE side.
        let _exclusive_guard = self.gdd_exclusive_guard(&artifact).await;

        // Fail-loud: an EXPLICIT signature is mandatory (commit_as, never
        // commit()), so an unset identity rejects rather than stamping a default.
        // An EMPTY / whitespace-only name or email is treated as unset too — a
        // present-but-blank config value must not stamp a degenerate signature.
        let identity = self
            .commit_identity()
            .cloned()
            .ok_or(GddToolError::CommitIdentityUnset)?;
        if identity.name.trim().is_empty() || identity.email.trim().is_empty() {
            return Err(GddToolError::CommitIdentityUnset);
        }
        // A promoted version must carry a provenance message — a blank one is a
        // caller bug, never a silent empty-message commit.
        if params.message.trim().is_empty() {
            return Err(GddToolError::EmptyCommitMessage);
        }

        // Trust DECISION on the repo root; the first-write CAS is deferred to
        // `reserve` just before the git write (so the session-scan / empty-band
        // reject below never leaves a pin).
        let plan = self.trust_gate(&params.repo_path, &artifact).await?;

        // The session's OPEN working-band file paths — the set to stage.
        let (band, session_paths) = self
            .session_working_paths(&artifact, &scope, &params.repo_path)
            .await?;
        // DL-405, DL-408: no leg writes an env file, so one here came from
        // outside GDD;
        // committing it would still stage it into git and the promoted graph.
        for sp in &session_paths {
            refuse_env_path(sp.rel().as_str(), sp.rel().as_str())?;
        }
        // D5c: NO file paths does NOT mean nothing to commit — a mode-2-only
        // session leaves open working-band GRAPH rows (locator-less nodes /
        // edges) with no file leg. That promotes HASHLESS (below). Only a TRULY
        // empty session (zero working rows of ANY kind) fails LOUD — never a
        // phantom version.
        let graph_only = session_paths.is_empty();
        if graph_only && !self.session_has_working_graph_rows(&scope, band).await? {
            return Err(GddToolError::NothingToCommit {
                artifact: artifact.artifact_id.to_string(),
            });
        }

        // ANTI-LAUNDERING DRIFT GATE (sol MAJOR): re-verify each UPSERT path's
        // LIVE bytes still hash to the working row's recorded `file_raw_hash`
        // BEFORE staging. An external / harness overwrite of a session file
        // between the GDD edit and this commit would otherwise be silently
        // laundered into the hylla-signed commit AND the promoted snapshot
        // (permanent graph<->git desync — the delete/move legs already gate this
        // via `expected_raw_hash`; the commit leg did not). Mirrors the delete
        // leg's decoupled `verify_raw_hash` pre-gate; a mismatch is a LOUD
        // `Drift` reject with ZERO commit/promote. The tiny verify->stage window
        // is the file-first residual every leg tolerates.
        for sp in &session_paths {
            if let SessionPath::Upsert {
                rel,
                expected_raw_hash,
            } = sp
            {
                let abs = Utf8Path::new(&params.repo_path).join(rel);
                self.gdd()
                    .verify_raw_hash(abs.as_str(), expected_raw_hash.as_str())?;
            }
        }

        // Reserve the trusted-root bind immediately before the first write. Held
        // for BOTH paths: the graph-only promote still mutates state under the
        // trusted root, so the TOFU first-write CAS binds uniformly (settle
        // releases it on any failure).
        let reservation = self.reserve(plan, &artifact).await?;
        // DL-86: arm the cancellation guard the instant the pin is held.
        let guard =
            ReservationGuard::new(self.trust().cloned(), artifact.clone(), vec![reservation]);
        let outcome: Result<GddCommitOutput, GddToolError> = async {
            if graph_only {
                // D5c HASHLESS promote: no file-backed content, so NO git commit
                // is minted and the mapping row records `git_hash: None`. A
                // promote failure here carries NO orphan commit (nothing was
                // written to git), so it propagates as a plain `Storage` fault —
                // NOT the orphan-carrying `PromoteAfterCommit`. All prior gates
                // (authority, band lock, identity KEEP, trust, reserve) already
                // ran identically to the file path.
                // DL-86: the hashless graph promote is the durable step — mark it
                // so an abort at the promote await PROMOTES the pin, not releases.
                guard.mark_landed();
                let report = self
                    .storage()
                    .promote_working(hylla_storage::PromoteWorking {
                        position: publication_position,
                        artifact: artifact.clone(),
                        band,
                        version: None,
                        label: None,
                        git_hash: None,
                        source_git_hash: self
                            .publication_source_git_hash(&artifact, publication_position)
                            .await?,
                    })
                    .await?;
                return Ok(GddCommitOutput::from_report(None, &report));
            }

            // The artifact's CURRENT hash->ordinal mapping, read ONCE before the
            // git write: (a) the NET-NO-OP guard's reuse-hash lookup, and (b) the
            // git leg's orphan/external-HEAD guard (sol MINOR) both consult it.
            // Read before the commit so a driver error here is a plain `Storage`
            // fault (nothing is committed yet — never an orphan
            // `PromoteAfterCommit`). Graph-only skipped it above (no git write).
            let recorded = self.storage().snapshot_versions(&artifact).await?;
            let recorded_hashes: std::collections::BTreeSet<String> =
                recorded.iter().filter_map(|m| m.git_hash.clone()).collect();

            // gix-commit FIRST (idempotent: an unchanged tree reuses HEAD's hash).
            // `params.branch` guards git's checked-out branch == the mapping's
            // branch key (fail-loud on mismatch/detached — no silent desync).
            let GitCommitOutcome {
                hash: commit,
                reused_head,
            } = git_commit_session(
                &params.repo_path,
                &params.branch,
                &session_paths,
                params.allow_dirty,
                &identity,
                &params.message,
                HeadMappingCtx {
                    recorded_hashes: &recorded_hashes,
                },
            )?;
            // NET-UNCHANGED FILE BYTES (injective hash->ordinal invariant): the
            // git leg REUSES HEAD's hash when the session's net disk bytes equal
            // the committed tree (tree == base). When that hash is ALREADY
            // recorded, re-recording it under a fresh ordinal would map ONE commit
            // to TWO ordinals (masking `as_of git_hash` first-match). DISTINCT from
            // orphan-retry, whose reused hash is NOT yet mapped; a FRESH commit's
            // hash is content-unique so it can never pre-exist here. `recorded` was
            // read just above (no promote has run since, so the set is current).
            //
            // TWO shapes hide behind the reused hash and MUST split (sol MAJOR —
            // judging on git bytes ALONE stranded real graph deltas): (a) a PURE
            // edit-then-revert whose working rows reverted to committed content —
            // no graph delta, a LOUD `NoOpSession` (promoting it would be the
            // non-injective double-map above, for zero gain); (b) a GENUINE graph
            // delta whose disk bytes never moved (`update_metadata` on a located
            // node, add/remove edge) — that MUST still advance the graph, so it
            // promotes HASHLESS (git_hash: None → no duplicate hash, injective
            // preserved), never stranded behind an abandon-only escape. No git
            // commit was minted on this path, so a promote failure is a plain
            // `Storage` fault (never an orphan-carrying `PromoteAfterCommit`).
            if let Some(m) = recorded
                .iter()
                .find(|m| m.git_hash.as_deref() == Some(commit.as_str()))
            {
                let committed_head = match self.storage().get_artifact(&artifact).await {
                    Ok(a) => Some(a.latest_version),
                    Err(StorageError::ArtifactNotFound(_)) => None,
                    Err(e) => return Err(e.into()),
                };
                if !self
                    .session_has_graph_delta(&scope, band, committed_head)
                    .await?
                {
                    return Err(GddToolError::NoOpSession {
                        commit,
                        snapshot: m.snapshot.value(),
                    });
                }
                // DL-86: the hashless graph promote (reused HEAD + genuine graph
                // delta) is the durable step — mark before its await.
                guard.mark_landed();
                let report = self
                    .storage()
                    .promote_working(hylla_storage::PromoteWorking {
                        position: publication_position,
                        artifact: artifact.clone(),
                        band,
                        version: None,
                        label: None,
                        git_hash: None,
                        source_git_hash: self
                            .publication_source_git_hash(&artifact, publication_position)
                            .await?,
                    })
                    .await?;
                return Ok(GddCommitOutput::from_report(None, &report));
            }
            // F5 (sol MAJOR): a REUSED but UNRECORDED HEAD (`reused_head` &&
            // `recorded.find` above missed). The orphan-RETRY recovery legitimately
            // reuses+records such a hash — it carries a genuine working-band graph
            // delta (its edits await promotion). But a PURE edit->revert / metadata
            // no-op that reverted to a PRE-EXISTING (already-committed or external)
            // HEAD must NOT mint a PHANTOM ordinal for a commit Hylla did not create
            // this call. Split on the graph delta (mirrors the recorded branch): NO
            // delta ⇒ LOUD reject (never a phantom version); a delta ⇒ fall through
            // to record (orphan-retry, proven by the orphan-retry test whose fresh
            // artifact has `committed_head: None` ⇒ delta ⇒ records).
            //
            // RESIDUAL (reconcile roadmap, HYLLA.md; DEFERRED AF): a metadata-only
            // change onto a truly EXTERNAL unmapped HEAD carries a delta, so it still
            // records `Some(H)` below — disambiguating that from an orphan-retry
            // needs durable orphan provenance, out of this batch's scope.
            if reused_head {
                let committed_head = match self.storage().get_artifact(&artifact).await {
                    Ok(a) => Some(a.latest_version),
                    Err(StorageError::ArtifactNotFound(_)) => None,
                    Err(e) => return Err(e.into()),
                };
                if !self
                    .session_has_graph_delta(&scope, band, committed_head)
                    .await?
                {
                    return match committed_head {
                        Some(head) => Err(GddToolError::NoOpSession {
                            commit,
                            snapshot: head.value(),
                        }),
                        None => Err(GddToolError::NothingToCommit {
                            artifact: artifact.artifact_id.to_string(),
                        }),
                    };
                }
            }
            // THEN promote the band, recording the hash->ordinal mapping. A
            // promote failure AFTER the commit landed is a LOUD orphan-carrying
            // error (retry is idempotent via the reused hash + write-once map).
            // DL-86: the git commit ALREADY landed (git_commit_session returned) —
            // there is NO await between it and this promote on the fresh path, so
            // marking here PROMOTES the pin on an abort at the promote await, never
            // releasing it to a rival who could build on our orphan commit.
            guard.mark_landed();
            let report = self
                .storage()
                .promote_working(hylla_storage::PromoteWorking {
                    position: publication_position,
                    artifact: artifact.clone(),
                    band,
                    version: None,
                    label: None,
                    git_hash: Some(commit.clone()),
                    source_git_hash: None,
                })
                .await
                .map_err(|source| GddToolError::PromoteAfterCommit {
                    commit: commit.clone(),
                    source,
                })?;
            Ok(GddCommitOutput::from_report(Some(commit), &report))
        }
        .await;
        // The commit leg's durable-mutation signal is the git commit itself,
        // carried by `landed_git_write`/[`GddToolError::PromoteAfterCommit`] — a
        // pre-commit reject (`NoOpSession`, `UnmappedGitHead`, dirty tree, identity)
        // mints/lands nothing, so `durable_mutation: false` here correctly releases.
        let settled = self.settle_reservations(guard, false, outcome).await;
        // D7/D8 release-on-failure symmetry: a degenerate first-write commit that
        // FAILS clears its just-bound pin (band-poisoning close); the normal
        // MATCHED case is inert and the explicit best-effort clear below owns it.
        session_pin.settle(settled.is_ok()).await;
        // D7/D8: on a successful promote the band is committed and its band index
        // never becomes head again (promote advances N->N+1), so its session
        // registry pin is dead. Clear it best-effort so the table does not
        // accumulate stale pins across the artifact's commit history — a clear
        // failure is a cosmetic residual (the band is never rebound), never a
        // reason to fail an already-durable commit, so it is logged, not surfaced.
        if settled.is_ok()
            && let Some(gate) = self.trust()
            && let Err(e) = gate.session_clear(&artifact, band).await
        {
            tracing::warn!(
                artifact_id = %artifact.artifact_id,
                branch = %artifact.branch,
                band,
                source = %e,
                "gdd session registry clear after commit failed (stale pin retained; harmless — band never rebound)"
            );
        }
        // Finding 4: drop the in-process BAND-SCOPED adoption claim on a successful
        // promote — the band is committed away, so its claim is dead. Harmless if
        // absent (an UNBOUND serve never binds the registry pin but still claims
        // here). Keeps the ephemeral set from accumulating across commits.
        if settled.is_ok() {
            self.gdd_adopted_bands
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .remove(&Self::adopted_band_key(&artifact, band));
        }
        settled
    }

    /// D7/D8 `hylla_gdd_abandon`: explicitly DISCARDS a GDD session — restores
    /// every session-touched worktree path to committed HEAD, then deletes the
    /// working-band rows. The caller-initiated counterpart of
    /// [`Self::run_gdd_commit`].
    ///
    /// Gate order mirrors every write leg: [`Self::enforce_write_session`]
    /// (authority + session-identity registry — a rival identity cannot discard
    /// another session's band) FIRST, then the EXCLUSIVE operation guard held over
    /// the WHOLE restore->abandon window (band-race close: no concurrent edit
    /// lands an open row between the scan and the band wipe), then
    /// [`Self::trust_gate`] (decision only — abandon DISCARDS, never TOFU-binds a
    /// first-write pin, so the plan is dropped without a reserve).
    ///
    /// ANTI-CLOBBER + CRASH-RESUME ([`Self::verify_abandon_undisturbed`], skipped
    /// under `force`): the gate is HEAD-aware, so EVERY session path — Upsert AND
    /// Remove — is checked against BOTH its expected pre-abandon state and the
    /// already-restored-to-HEAD state:
    /// - [`SessionPath::Upsert`]: live bytes still hash to the working-row
    ///   `file_raw_hash` (normal), OR already equal committed HEAD (a crashed prior
    ///   abandon restored them — RESUMABLE). Neither ⇒ LOUD [`GddToolError::Drift`]
    ///   / [`GddToolError::NotFound`] (external overwrite/delete), never discarded.
    /// - [`SessionPath::Remove`] (session-DELETED, HEAD had it): absent (normal) OR
    ///   present with HEAD bytes (already restored). Present with NON-HEAD bytes ⇒
    ///   an external RECREATE that a HEAD restore would silently clobber, so it is a
    ///   LOUD [`GddToolError::Drift`] — closing U4 finding 4. `force` restores to
    ///   HEAD regardless.
    ///
    /// ORDERING (load-bearing): the file restore runs BEFORE the graph abandon. A
    /// restore failure must not strand a wiped band — a restored-files-but-band-
    /// alive state is RESUMABLE (a retry re-abandons: the HEAD-aware gate now
    /// ACCEPTS the already-restored bytes instead of drift-rejecting them, U4
    /// finding 3), the inverse (band gone, files un-restored) is NOT. The registry
    /// pin is cleared LAST so the discarded band frees for the next session.
    async fn run_gdd_abandon(
        &self,
        params: GddAbandonParams,
    ) -> Result<GddAbandonOutput, GddToolError> {
        let artifact = ArtifactRef::new(&params.artifact_id, &params.branch)?;
        let scope = Scope::Artifact(artifact.clone());

        // Authority + session-identity gate FIRST — a bound spawn abandoning
        // outside its pinned artifact/branch, or a RIVAL identity discarding
        // another session's band, is refused before anything is read or restored.
        // A normal abandon MATCHES the session's own pin (inert guard); abandon
        // clears the pin EXPLICITLY at the end, so the guard is only a backstop
        // for a degenerate first-write abandon aborted mid-flight.
        let _session_pin = self.enforce_resolution_session(&artifact).await?;

        // Hold the EXCLUSIVE operation guard across the whole restore->abandon window
        // (band-race close, mirroring `run_gdd_commit`): no concurrent edit lands
        // an open working row in the band between the path scan and the wipe.
        let _exclusive_guard = self.gdd_exclusive_guard(&artifact).await;

        // Trust DECISION on the repo root (fail-closed on untrusted). Abandon takes
        // NO reserve/TOFU bind — it discards, never establishes a first-write pin —
        // so the returned plan is dropped (the decision is enforced inside
        // `trust_gate`, which returns `Err` on an untrusted root).
        let _plan = self.trust_gate(&params.repo_path, &artifact).await?;

        // The session's OPEN + REMOVED file paths — the exact set to restore,
        // single-sourced with the commit leg's stager.
        let (band, session_paths) = self
            .session_working_paths(&artifact, &scope, &params.repo_path)
            .await?;

        // ANTI-CLOBBER + CRASH-RESUME GATE (unless `force`): verify EVERY session
        // path (Upsert AND Remove) is either in its expected pre-abandon state OR
        // already restored to HEAD (a prior abandon that crashed after the restore
        // but before the band wipe), refusing a clobber OBSERVED AT THIS INSTANT
        // with ZERO restore/abandon. HEAD-aware, so the retry after such a crash is
        // truly RESUMABLE (U4 findings 3+4). REMOVE paths are checked too.
        //
        // F7 (residual, AF-note): this is a check-then-use pair — the
        // `_exclusive_guard` is PROCESS-LOCAL and cannot bind a NON-Hylla writer,
        // so a foreign write
        // landing in the verify->restore window is still clobbered despite this
        // gate. That is the ratified external-writer residual (GDD targets
        // TRUSTED, dev-owned repos ONLY; external-commit detection is the roadmap
        // path — HYLLA.md GDD edit leg), NOT a guarantee this gate can make. The
        // verify's contract is therefore intra-process + point-in-time, never
        // anti-clobber vs a concurrent external process.
        if !params.force {
            self.verify_abandon_undisturbed(&params.repo_path, &session_paths)?;
        }

        // FILE side FIRST (see ordering above): restore each touched path to HEAD.
        let restored_paths = git_restore_session(&params.repo_path, &session_paths)?;

        // GRAPH side LAST: delete every working-band row + re-open first-edit-closed
        // committed originals (restore HEAD), atomically in storage.
        let report = self.storage().abandon_working_band(&artifact).await?;

        // Free the band's session-registry pin so the next session rebinds it. The
        // band is discarded, so an uncleared pin would BLOCK a legitimate fresh
        // session on the same band — clearing is part of the abandon contract, so
        // it is surfaced (`registry_cleared`), and a driver failure fails LOUD
        // (unlike the commit leg's best-effort clear, where the band is never
        // rebound so a stale pin is harmless).
        //
        // U4 finding 8 (NO-SILENT-CAPS): the restore + band-wipe legs ALREADY
        // succeeded here. A pin-clear driver failure must NOT drop that completed
        // work silently — emit the destructive-action report LOUD (restored paths
        // + wiped-row counts) BEFORE propagating, so the caller can distinguish
        // "nothing happened" from "everything happened but the pin clear failed".
        // The retry heals (rows gone -> `session_working_paths` empty -> a fresh
        // `abandon_working_band` no-op + the clear retried).
        let registry_cleared = match self.trust() {
            Some(gate) => match gate.session_clear(&artifact, band).await {
                Ok(cleared) => cleared,
                Err(e) => {
                    tracing::error!(
                        artifact_id = %artifact.artifact_id,
                        branch = %artifact.branch,
                        band,
                        restored_paths = ?restored_paths,
                        nodes_removed = report.nodes_removed,
                        edges_removed = report.edges_removed,
                        committed_rows_reopened = report.committed_rows_reopened,
                        source = %e,
                        "gdd abandon COMPLETED the restore + band wipe but the \
                         session-pin clear FAILED; the destructive actions above \
                         are durable (retry re-runs the idempotent clear over an \
                         already-empty band)"
                    );
                    return Err(e.into());
                }
            },
            None => false,
        };

        // Finding 4: drop the in-process BAND-SCOPED adoption claim — the band's
        // working rows are wiped, so a later re-stranding of the same band index
        // must RE-PROBE (never inherit this settled claim). Harmless if absent.
        self.gdd_adopted_bands
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .remove(&Self::adopted_band_key(&artifact, band));

        Ok(GddAbandonOutput::from_report(
            restored_paths,
            &report,
            registry_cleared,
        ))
    }

    /// D7/D8 abandon pre-flight (skipped under `force`): verifies every session
    /// path is safe to restore-to-HEAD, HEAD-aware so a crashed prior abandon is
    /// RESUMABLE (U4 finding 3) AND an external recreate of a session-deleted path
    /// OBSERVED AT VERIFY TIME is not silently clobbered (U4 finding 4). This is a
    /// POINT-IN-TIME, INTRA-PROCESS check: a foreign writer racing in the
    /// verify->restore window is the ratified external-writer residual (F7 AF-note;
    /// external-commit detection = roadmap), which a process-local guard cannot
    /// cover — the caller must not read anti-clobber-vs-external-writers into it.
    /// Opens the repo ONCE with
    /// [`gix::open::Options::isolated`] (no repo-config filter drivers), resolves
    /// committed HEAD once, then per path:
    /// - [`SessionPath::Upsert`]: PASS if live bytes hash to the working-row
    ///   `file_raw_hash` (normal edited state); else PASS only if the live state
    ///   already EQUALS HEAD (present==HEAD blob, or absent when HEAD is absent —
    ///   a session-created file a prior abandon already deleted), else surface the
    ///   original [`GddToolError::Drift`]/[`GddToolError::NotFound`] LOUD.
    /// - [`SessionPath::Remove`] (session deleted it; HEAD had it): PASS if absent
    ///   (normal post-delete) OR present with HEAD bytes (already restored); a
    ///   present NON-HEAD file is an external recreate ⇒ LOUD
    ///   [`GddToolError::Drift`] (a HEAD restore would clobber it).
    ///
    /// Mutation-free: touches NEITHER disk NOR graph — a failure rejects the whole
    /// abandon before [`git_restore_session`] runs, so no path is half-restored.
    fn verify_abandon_undisturbed(
        &self,
        repo_path: &str,
        session_paths: &[SessionPath],
    ) -> Result<(), GddToolError> {
        let repo = gix::open_opts(
            std::path::Path::new(repo_path),
            gix::open::Options::isolated(),
        )
        .map_err(|e| match e {
            gix::open::Error::NotARepository { .. } => GddToolError::NotAGitRepo {
                path: repo_path.to_string(),
            },
            other => GddToolError::Git {
                stage: "abandon_verify_open",
                detail: other.to_string(),
            },
        })?;
        let git_err = |stage: &'static str, e: &dyn std::fmt::Display| GddToolError::Git {
            stage,
            detail: e.to_string(),
        };
        let head_tree_id = repo
            .head_tree_id_or_empty()
            .map_err(|e| git_err("abandon_verify_head_tree", &e))?
            .detach();
        let head_tree = repo
            .find_tree(head_tree_id)
            .map_err(|e| git_err("abandon_verify_find_tree", &e))?;

        // The committed-HEAD blob bytes for a repo-relative path (`None` = absent
        // from HEAD). A non-blob entry (tree/symlink/submodule) at a session FILE
        // path is a corrupt/unexpected HEAD — LOUD, mirroring `git_restore_session`.
        let head_blob = |rel: &Utf8Path| -> Result<Option<Vec<u8>>, GddToolError> {
            match head_tree
                .lookup_entry_by_path(rel.as_std_path())
                .map_err(|e| git_err("abandon_verify_tree_lookup", &e))?
            {
                Some(entry) if entry.mode().is_blob() => Ok(Some(
                    entry
                        .object()
                        .map_err(|e| git_err("abandon_verify_tree_object", &e))?
                        .into_blob()
                        .take_data(),
                )),
                Some(entry) => Err(git_err(
                    "abandon_verify_kind",
                    &format!(
                        "HEAD entry for {rel} is {} (not a regular blob)",
                        entry.mode().as_str()
                    ),
                )),
                None => Ok(None),
            }
        };

        for sp in session_paths {
            let rel = sp.rel();
            let abs = Utf8Path::new(repo_path).join(rel);
            let head = head_blob(rel)?;
            match sp {
                SessionPath::Upsert {
                    expected_raw_hash, ..
                } => match self
                    .gdd()
                    .verify_raw_hash(abs.as_str(), expected_raw_hash.as_str())
                {
                    // Normal: live still hashes to the working row's value.
                    Ok(()) => {}
                    // Else RESUME-tolerate an already-restored-to-HEAD state; a live
                    // state matching NEITHER is a genuine external clobber → surface
                    // the original drift/not-found LOUD.
                    Err(orig) => {
                        if !abandon_live_matches_head(abs.as_str(), head.as_deref())? {
                            return Err(orig.into());
                        }
                    }
                },
                SessionPath::Remove { .. } => match std::fs::read(abs.as_str()) {
                    // Absent = the session's post-delete state (nothing to clobber).
                    Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                    Err(e) => {
                        return Err(git_err("abandon_verify_remove_read", &e));
                    }
                    // Present with HEAD bytes = already restored (RESUMABLE); present
                    // with NON-HEAD bytes = external recreate a restore would clobber.
                    Ok(live) => {
                        if head.as_deref() != Some(live.as_slice()) {
                            return Err(GddToolError::Drift {
                                path: abs.to_string(),
                            });
                        }
                    }
                },
            }
        }
        Ok(())
    }

    /// D5c — TRUE iff the session left OPEN working-band GRAPH rows with no file
    /// leg: a locator-less NODE, or ANY edge, opened at a working snapshot in
    /// `band`. [`Self::session_working_paths`] already yields every FILE-backed
    /// row as a path, so this is consulted ONLY when that set is empty — to tell
    /// a promotable mode-2-only session (add_node / add_edge / remove_edge /
    /// update_metadata) apart from a TRULY empty one ([`GddToolError::NothingToCommit`]).
    /// Both streams are cursor-drained but short-circuit on the FIRST match (the
    /// promote re-stamps the whole band regardless of the count). A locator-BEARING
    /// working node cannot reach here: it would have produced a `SessionPath`, so
    /// `session_working_paths` would not have been empty.
    async fn session_has_working_graph_rows(
        &self,
        scope: &Scope,
        band: i64,
    ) -> Result<bool, GddToolError> {
        let mut nodes = self.storage().nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        while let Some(row) = nodes.next().await {
            let node = row?;
            let start = node.version.version_start;
            if node.core.locator.is_none() && start.band() == band && start.is_working() {
                return Ok(true);
            }
        }
        drop(nodes);
        let mut edges = self.storage().edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        while let Some(row) = edges.next().await {
            let start = row?.version.version_start;
            if start.band() == band && start.is_working() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// TRUE iff the session's OPEN working-band graph rows carry a GENUINE delta
    /// vs the committed HEAD — promoting them advances graph state rather than
    /// minting a phantom no-op snapshot. Consulted ONLY on the net-unchanged-FILE-
    /// bytes path (`run_gdd_commit`'s git leg reused HEAD's already-recorded hash,
    /// tree == base): it SPLITS a graph change whose disk bytes never moved
    /// (`update_metadata` on a located node; add/remove edge in a byte-reverted
    /// session) — which MUST promote HASHLESS, never strand behind an abandon-only
    /// escape (the D5c data-loss trap: a real graph delta was permanently
    /// uncommittable) — from a PURE edit-then-revert whose working rows reverted to
    /// the committed content (a true [`GddToolError::NoOpSession`], no delta to
    /// promote, re-recording the reused hash would be non-injective).
    ///
    /// Delta signals (any ONE short-circuits): a locator-LESS working node or ANY
    /// working-band edge (an add/remove mint with no committed counterpart), OR a
    /// located working node whose `content_fingerprint` differs from its committed
    /// counterpart at `committed_head` (a content/metadata change with unmoved
    /// bytes). A located node whose fingerprint MATCHES committed is a reverted
    /// edit — NOT a delta. A `None` `committed_head` (no committed baseline) treats
    /// every located working node as a delta (promote rather than strand).
    async fn session_has_graph_delta(
        &self,
        scope: &Scope,
        band: i64,
        committed_head: Option<Snapshot>,
    ) -> Result<bool, GddToolError> {
        // Committed-HEAD content fingerprints keyed by node id (read ONCE as-of the
        // committed head; empty when there is no baseline → every located working
        // node reads as a delta below).
        let mut committed_fp: std::collections::BTreeMap<NodeId, HashHex> =
            std::collections::BTreeMap::new();
        if let Some(head) = committed_head {
            let mut cstream = self.storage().nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(head)),
                ..Default::default()
            });
            while let Some(row) = cstream.next().await {
                let n = row?;
                committed_fp.insert(n.core.id.clone(), n.core.content_fingerprint());
            }
        }
        // Working-band NODES: a locator-less mint OR a content-changed located node
        // is a delta; a located node matching its committed fingerprint is a revert.
        let mut nodes = self.storage().nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        while let Some(row) = nodes.next().await {
            let node = row?;
            let start = node.version.version_start;
            if start.band() != band || !start.is_working() {
                continue;
            }
            if node.core.locator.is_none() {
                return Ok(true);
            }
            match committed_fp.get(&node.core.id) {
                Some(fp) if *fp == node.core.content_fingerprint() => {}
                _ => return Ok(true),
            }
        }
        drop(nodes);
        // Working-band EDGES: any add/remove is a graph delta with no file leg.
        let mut edges = self.storage().edges(EdgeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        while let Some(row) = edges.next().await {
            let start = row?.version.version_start;
            if start.band() == band && start.is_working() {
                return Ok(true);
            }
        }
        Ok(false)
    }

    /// Collects the session's touched FILE paths (repo-relative) — the exact set
    /// `hylla_gdd_commit` stages — as `(band, session_paths)` where each entry is
    /// a [`SessionPath`] tagged `Upsert` (live bytes + expected `file_raw_hash`
    /// for the commit drift gate) or `Remove`, and `band` is the working band the
    /// promote targets (`max(committed head band, 1)`, single-sourced with
    /// [`Self::next_working`]).
    ///
    /// TWO leg shapes contribute, because a whole-file session leaves TWO row
    /// kinds behind (a HEAD-open read alone would miss the second, the delete/
    /// move-source BLOCKER this fixes):
    ///
    /// - **UPSERTS** — OPEN rows whose `version_start` is a WORKING snapshot in
    ///   `band` (create / edit / move-DESTINATION). Their live disk bytes go into
    ///   the tree. A legacy band-0 raw-committed row (`Snapshot::new(1)`,
    ///   `band()==0`) is NOT working-in-band, so it is excluded (an untouched
    ///   committed file is never re-staged — that also keeps its tree mode
    ///   untouched).
    /// - **REMOVALS** — paths present at the COMMITTED HEAD but NO LONGER open at
    ///   HEAD (`delete_file`, and a `move_file` SOURCE). A delete/move CLOSES the
    ///   node's window at a working `version_end`, so the row vanishes from the
    ///   HEAD-open read entirely; it is recovered as the set-difference
    ///   `{committed-head file paths} \ {currently-open file paths}`. The
    ///   committed-head state is read AS-OF the artifact's recorded
    ///   `latest_version` (a fresh, never-committed artifact has NONE → no path
    ///   can pre-exist → empty removal set). `git_commit_session` then reads each
    ///   removal from disk, gets `NotFound`, and REMOVES it from the tree — so a
    ///   committed delete/move-source lands in the promoted commit instead of
    ///   being silently stranded (graph<->git desync).
    ///
    /// A create-then-delete WITHIN one session is in NEITHER set (not committed-
    /// head, not open) and correctly never enters the tree. Locator-less mode-2
    /// rows contribute no path; a session of ONLY such rows yields an EMPTY set →
    /// the caller's `NothingToCommit` gate.
    async fn session_working_paths(
        &self,
        artifact: &ArtifactRef,
        scope: &Scope,
        repo_path: &str,
    ) -> Result<(i64, Vec<SessionPath>), GddToolError> {
        let band = self.artifact_head_band(artifact).await?.max(1);
        let workdir = canonicalize_for_trust(repo_path)?;

        // Pass 1 — HEAD (open rows): the UPSERT set (open working-band paths) plus
        // `open_paths` = EVERY currently-open file path (the minuend's subtrahend
        // for the removal set-difference below).
        let mut upsert_seen = std::collections::BTreeSet::new();
        let mut paths = Vec::new();
        let mut open_paths = std::collections::BTreeSet::new();
        let mut stream = self.storage().nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        while let Some(row) = stream.next().await {
            let node = row?;
            let Some(locator) = node.core.locator.as_ref() else {
                continue;
            };
            let rel = relativize_to_workdir(workdir.as_std_path(), &locator.file_path)?;
            open_paths.insert(rel.clone());
            let start = node.version.version_start;
            if start.band() == band && start.is_working() && upsert_seen.insert(rel.clone()) {
                paths.push(SessionPath::Upsert {
                    rel,
                    expected_raw_hash: locator.file_raw_hash.clone(),
                });
            }
        }

        // Pass 2 — REMOVALS: committed-head file paths no longer open at HEAD
        // (delete / move-source). Read AS-OF the recorded committed head; a fresh
        // artifact (no committed history) has none, so nothing can be removed.
        let committed_head = match self.storage().get_artifact(artifact).await {
            Ok(m) => Some(m.latest_version),
            Err(StorageError::ArtifactNotFound(_)) => None,
            Err(e) => return Err(e.into()),
        };
        if let Some(head) = committed_head {
            let mut removed_seen = std::collections::BTreeSet::new();
            let mut hstream = self.storage().nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(head)),
                ..Default::default()
            });
            while let Some(row) = hstream.next().await {
                let node = row?;
                let Some(locator) = node.core.locator.as_ref() else {
                    continue;
                };
                let rel = relativize_to_workdir(workdir.as_std_path(), &locator.file_path)?;
                if !open_paths.contains(&rel) && removed_seen.insert(rel.clone()) {
                    paths.push(SessionPath::Remove { rel });
                }
            }
        }
        Ok((band, paths))
    }
}

/// One repo-relative path `hylla_gdd_commit` stages, TAGGED by how the session
/// changed it — so the commit leg (a) drift-gates each UPSERT's live bytes and
/// (b) drops each REMOVAL from the tree UNCONDITIONALLY (never re-stages a
/// resurrected file), instead of inferring the op from disk presence (the old
/// laundering vector: a tampered/resurrected file read `Ok` was silently
/// upserted).
///
/// - `Upsert` — a create/edit/move-destination OPEN working row. Carries the
///   `file_raw_hash` the session last wrote (the commit-time drift gate's
///   expected value); its LIVE bytes go into the tree.
/// - `Remove` — a delete / move-SOURCE closed this session. No live bytes: it
///   is removed from the tree regardless of what is (now) on disk.
#[derive(Debug, Clone, PartialEq, Eq)]
enum SessionPath {
    /// A path whose live disk bytes are staged; `expected_raw_hash` is the
    /// working row's `file_raw_hash` the commit re-verifies against (drift gate).
    Upsert {
        /// Repo-relative path.
        rel: Utf8PathBuf,
        /// The `file_raw_hash` the GDD session last wrote — commit fails LOUD
        /// (`Drift`) if the live bytes no longer hash to this.
        expected_raw_hash: HashHex,
    },
    /// A path removed this session; dropped from the tree unconditionally.
    Remove {
        /// Repo-relative path.
        rel: Utf8PathBuf,
    },
}

impl SessionPath {
    /// The repo-relative path, regardless of op (the DirtyTree session-set key).
    fn rel(&self) -> &Utf8PathBuf {
        match self {
            SessionPath::Upsert { rel, .. } | SessionPath::Remove { rel } => rel,
        }
    }
}

/// One file-leg path in both terms it is needed in.
#[derive(Debug)]
struct LegPath {
    /// Relative to the artifact root: what the graph keys on and the caller sees.
    rel: String,
    /// The recorded checkout joined to `rel`: what bage and the trust gate touch.
    disk: String,
}

/// Refuses a leg whose target, as `checked` names it, is an env file
/// (DL-405, DL-408). Called on the path as named AND as the filesystem
/// resolves it, so a symlink cannot carry a read or write to an env file
/// under another name.
fn refuse_env_path(named: &str, checked: &str) -> Result<(), GddToolError> {
    if hylla_model::is_never_ingested(Utf8Path::new(checked)) {
        return Err(GddToolError::EnvPath {
            path: named.to_owned(),
        });
    }
    Ok(())
}

/// Refuses any caller path that is absolute, climbs with `..`, or names the root
/// itself, and answers it rebuilt from its components, so `pkg//a.go`,
/// `./pkg/a.go` and `pkg/a.go/` all mint the one id `pkg/a.go`.
fn root_relative(raw: &str) -> Result<Utf8PathBuf, GddToolError> {
    let refuse = |reason| GddToolError::PathNotRootRelative {
        path: raw.to_string(),
        reason,
    };
    let path = Utf8Path::new(raw);
    if raw.is_empty() {
        return Err(refuse("it is empty"));
    }
    if path.is_absolute() || path.has_root() {
        return Err(refuse("it is absolute"));
    }
    let mut rel = Utf8PathBuf::new();
    for component in path.components() {
        match component {
            camino::Utf8Component::Normal(part) => rel.push(part),
            camino::Utf8Component::CurDir => {}
            camino::Utf8Component::ParentDir => return Err(refuse("it contains '..'")),
            camino::Utf8Component::RootDir | camino::Utf8Component::Prefix(_) => {
                return Err(refuse("it is absolute"));
            }
        }
    }
    if rel.as_str().is_empty() {
        return Err(refuse("it names the root itself, not a file"));
    }
    Ok(rel)
}

/// Canonicalizes `path` to its real on-disk form (resolving symlinks + `..`)
/// for the DL-12 trust check. A create / move-destination leaf need not exist
/// yet: on `NotFound`, canonicalize the existing PARENT (which resolves every
/// symlink in the prefix — the escape vector) and re-attach the not-yet-present
/// final component. Any other IO failure — or a non-UTF-8 canonical path — is a
/// LOUD [`GddToolError::TrustPath`]; an unresolvable path is never trust-checked
/// against its raw (potentially symlinked) form.
fn canonicalize_for_trust(path: &str) -> Result<Utf8PathBuf, GddToolError> {
    let raw = std::path::Path::new(path);
    let real = match std::fs::canonicalize(raw) {
        Ok(p) => p,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let parent = raw.parent().ok_or_else(|| GddToolError::TrustPath {
                path: path.to_string(),
                source: std::io::Error::new(
                    std::io::ErrorKind::NotFound,
                    "no parent directory to anchor the trust check on",
                ),
            })?;
            let file = raw.file_name().ok_or_else(|| GddToolError::TrustPath {
                path: path.to_string(),
                source: std::io::Error::new(
                    std::io::ErrorKind::InvalidInput,
                    "path has no final component",
                ),
            })?;
            std::fs::canonicalize(parent)
                .map_err(|source| GddToolError::TrustPath {
                    path: path.to_string(),
                    source,
                })?
                .join(file)
        }
        Err(source) => {
            return Err(GddToolError::TrustPath {
                path: path.to_string(),
                source,
            });
        }
    };
    Utf8PathBuf::from_path_buf(real).map_err(|bad| GddToolError::TrustPath {
        path: bad.to_string_lossy().into_owned(),
        source: std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "canonical path is not valid UTF-8",
        ),
    })
}

/// Re-writes a node-locator `file_path` to its repo-RELATIVE form for git tree
/// staging.
///
/// An ALREADY-RELATIVE `file_path` is returned UNCHANGED: since DL-348 item 4 a
/// locator is relative to the artifact root, which is the repo root git stages
/// against, so it is already the answer. Passing it to `canonicalize` instead
/// would resolve it against the SERVING PROCESS'S `cwd` — a directory with
/// nothing to do with the artifact — and a cwd that happened to hold the same
/// relative path would stage bytes from an unrelated tree.
///
/// An ABSOLUTE one (a locator minted before the ruling) still strips:
/// canonicalizes both `file_path` and `workdir_canon` (already
/// canonical) so the strip is symlink-stable (macOS `/var`→`/private/var`), then
/// strips the prefix. A DELETED / moved-away session file cannot canonicalize
/// itself — it falls back to canonicalizing the still-present PARENT dir and
/// re-attaching the leaf (the SAME symlink-resolution the trust gate uses), so a
/// removal's rel-path still matches git's own relative `status` location (a raw
/// `/var/...` strip against a `/private/var/...` workdir would leak the absolute
/// path and false-trip the DirtyTree scan). A path genuinely outside the worktree
/// is left absolute (git staging then LOUD-fails on it, never silently
/// mis-locates). A non-UTF-8 result is a LOUD [`GddToolError`].
fn relativize_to_workdir(
    workdir_canon: &std::path::Path,
    file_path: &Utf8Path,
) -> Result<Utf8PathBuf, GddToolError> {
    // A relative locator is ALREADY the answer, and canonicalizing it would
    // resolve it against the serving process's `cwd` — a directory with nothing
    // to do with the artifact — silently staging bytes from an unrelated tree
    // whenever that cwd happens to hold the same relative path.
    if file_path.is_relative() {
        return Ok(file_path.to_owned());
    }
    let abs = match std::fs::canonicalize(file_path.as_std_path()) {
        Ok(p) => p,
        // Absent leaf (deleted / moved source): canonicalize the existing parent
        // and re-attach the filename so the prefix strip stays symlink-stable.
        Err(_) => match (file_path.parent(), file_path.file_name()) {
            (Some(parent), Some(name)) => std::fs::canonicalize(parent.as_std_path())
                .map(|c| c.join(name))
                .unwrap_or_else(|_| file_path.as_std_path().to_path_buf()),
            _ => file_path.as_std_path().to_path_buf(),
        },
    };
    let rel = abs.strip_prefix(workdir_canon).unwrap_or(abs.as_path());
    Utf8PathBuf::from_path_buf(rel.to_path_buf()).map_err(|bad| GddToolError::TrustPath {
        path: bad.to_string_lossy().into_owned(),
        source: std::io::Error::new(
            std::io::ErrorKind::InvalidData,
            "repo-relative path is not valid UTF-8",
        ),
    })
}

/// The committed hash->ordinal mapping context [`git_commit_session`]'s
/// orphan/external-HEAD guard consults: the git hashes ALREADY recorded in the
/// artifact's `snapshot_versions`. An EMPTY set means NOTHING is mapped by hash
/// yet — unborn / first commit, OR a HASHLESS-only history (a graph-only D5c
/// promote or an MCP semver ingest, every row `git_hash: None`) — so there is no
/// recorded hash to bury and the guard is EXEMPT; a NON-empty set arms it. Keyed
/// on recorded-hash EMPTINESS, not mere mapping-row presence, so a first FILE
/// commit onto a pre-existing external base is never spuriously rejected. Read
/// once by the caller before the git write; bundled so the leg's signature stays
/// small.
struct HeadMappingCtx<'a> {
    /// The git hashes present in the artifact's `snapshot_versions` mapping.
    /// EMPTY ⇒ guard OFF (no recorded hash can be buried).
    recorded_hashes: &'a std::collections::BTreeSet<String>,
}

/// The outcome of [`git_commit_session`]: the resulting commit `hash` plus whether
/// it was REUSED from a pre-existing HEAD (`tree == base`, no new commit minted)
/// rather than freshly MINTED. `reused_head` is load-bearing for the F5 promote
/// discrimination: a reused hash whose provenance is NOT proven by the mapping
/// must never mint a phantom ordinal for a pure revert (a minted hash is always
/// content-unique, so it can never collide with a pre-existing HEAD).
#[derive(Debug)]
struct GitCommitOutcome {
    /// The commit hash the promote records (or reuses).
    hash: String,
    /// TRUE iff `hash` is a REUSED pre-existing HEAD (`tree == base`), FALSE iff
    /// freshly minted by `commit_as`.
    reused_head: bool,
}

/// D5b commit leg: gix-commits the session-touched paths and returns the commit
/// hash. Product code NEVER shells out to git — the whole pipeline is in-process
/// gix with [`gix::open::Options::isolated`] (drops env-borne config /
/// `GIT_*` injection), so it never runs repo-config filter drivers.
///
/// Steps: (0) BRANCH guard — the git worktree's checked-out branch MUST equal
/// `expected_branch` (the mapping's branch key); a mismatch or detached HEAD is
/// a LOUD [`GddToolError::GitBranchMismatch`] BEFORE any staging, so the promoted
/// snapshot can never land on a git branch different from the one it is recorded
/// under (graph<->git branch desync); (1) DirtyTree guard — unless `allow_dirty`,
/// any worktree/index/tree change OUTSIDE the session set is a LOUD reject
/// (anti-laundering); (2) build the target tree = HEAD tree with each
/// [`SessionPath::Upsert`]'s CURRENT disk bytes staged and each
/// [`SessionPath::Remove`] dropped UNCONDITIONALLY (never re-read — a resurrected
/// removed path is not laundered back in); (3) if the target tree equals HEAD's
/// tree, the session was already committed — REUSE HEAD's hash (the idempotent
/// orphan-retry path, never an empty commit); (4a) on the MINT path, if HEAD is
/// unmapped while RECORDED git hashes exist (orphan/external commit), fail LOUD
/// rather than burying it — hoisted BEFORE the index refresh so a reject leaves
/// the index unmutated; (4) otherwise `commit_as` with the EXPLICIT
/// [`CommitIdentity`](crate::CommitIdentity) signature (NEVER `commit()`, which reads user gitconfig)
/// onto HEAD; (5) refresh the worktree index to the new tree so `git status`
/// reads clean.
///
/// `mapping` = the artifact's current `snapshot_versions` git-hash set (read once
/// by the caller before this write), consulted only by the (4a) orphan guard; an
/// EMPTY set exempts it (nothing recorded to bury).
///
/// # Errors
/// [`GddToolError::NotAGitRepo`] on a non-worktree root;
/// [`GddToolError::GitBranchMismatch`] on a checked-out branch != `expected_branch`
/// (or detached HEAD); [`GddToolError::UnmappedGitHead`] on a mint onto an
/// orphan/external HEAD; [`GddToolError::Git`] on any gix object-db/ref/tree/
/// index/status failure; [`GddToolError::DirtyTree`] on non-session dirt without
/// `allow_dirty`.
fn git_commit_session(
    repo_path: &str,
    expected_branch: &str,
    session_paths: &[SessionPath],
    allow_dirty: bool,
    identity: &crate::CommitIdentity,
    message: &str,
    mapping: HeadMappingCtx<'_>,
) -> Result<GitCommitOutcome, GddToolError> {
    // Only a genuine "not a repository" maps to the typed NotAGitRepo; every
    // other open failure (permission-denied / corrupt-config / IO) keeps its
    // source rendered under `Git{stage:"open"}` rather than being misdiagnosed
    // as an absent worktree (wrap-with-context, never discard the cause).
    let repo = gix::open_opts(
        std::path::Path::new(repo_path),
        gix::open::Options::isolated(),
    )
    .map_err(|e| match e {
        gix::open::Error::NotARepository { .. } => GddToolError::NotAGitRepo {
            path: repo_path.to_string(),
        },
        other => GddToolError::Git {
            stage: "open",
            detail: other.to_string(),
        },
    })?;
    let workdir = repo
        .workdir()
        .ok_or_else(|| GddToolError::NotAGitRepo {
            path: repo_path.to_string(),
        })?
        .to_path_buf();

    // (0) BRANCH guard: the commit lands on git's checked-out ref, but the
    // hash->ordinal mapping is recorded under `expected_branch` — commit them on
    // DIFFERENT branches and the graph silently desyncs from git. `head_name`
    // returns the symbolic-ref name (works for an UNBORN branch too — the target
    // ref need not exist yet), or `None` for a DETACHED HEAD (whose commit would
    // be orphaned on the next checkout). Either divergence fails LOUD here,
    // before any tree is staged. `shorten` maps `refs/heads/main` -> `main`.
    let head_ref = repo.head_name().map_err(|e| GddToolError::Git {
        stage: "head_name",
        detail: e.to_string(),
    })?;
    let actual_branch = head_ref.as_ref().map(|full| full.shorten().to_string());
    if actual_branch.as_deref() != Some(expected_branch) {
        return Err(GddToolError::GitBranchMismatch {
            expected: expected_branch.to_string(),
            actual: actual_branch,
        });
    }
    // F6 (sol PARTIAL): commit onto the CAPTURED full ref
    // (`refs/heads/<expected>`), NOT the literal dynamic `"HEAD"`. If HEAD is
    // switched/detached externally between this guard and the commit_as below,
    // targeting the captured ref keeps the promoted snapshot on the branch it is
    // MAPPED under — closing the ref-vs-mapping desync deterministically for the
    // in-process window (a cross-process HEAD move remains the documented reconcile
    // residual, HYLLA.md). The guard just proved HEAD is on `expected_branch`, so
    // `head_ref` is `Some`; a `None` here is an unreachable logic fault (typed).
    let commit_ref = head_ref
        .as_ref()
        .map(std::string::ToString::to_string)
        .ok_or_else(|| GddToolError::Git {
            stage: "head_name",
            detail: "HEAD detached after the branch guard".to_string(),
        })?;

    let session: std::collections::BTreeSet<&Utf8PathBuf> =
        session_paths.iter().map(SessionPath::rel).collect();

    // (1) DirtyTree guard. `status` (per-file untracked) yields every
    // tree<->index<->worktree change; any location NOT in the session set is a
    // launder-risk reject unless the caller explicitly opted in.
    if !allow_dirty {
        let git_err = |stage: &'static str, e: &dyn std::fmt::Display| GddToolError::Git {
            stage,
            detail: e.to_string(),
        };
        let iter = repo
            .status(gix::progress::Discard)
            .map_err(|e| git_err("status", &e))?
            .untracked_files(gix::status::UntrackedFiles::Files)
            .into_iter(None::<gix::bstr::BString>)
            .map_err(|e| git_err("status", &e))?;
        let mut violations = Vec::new();
        for item in iter {
            let item = item.map_err(|e| git_err("status", &e))?;
            let rel = Utf8PathBuf::from(item.location().to_string());
            if !session.contains(&rel) {
                violations.push(rel.into_string());
            }
        }
        if !violations.is_empty() {
            violations.sort();
            violations.dedup();
            return Err(GddToolError::DirtyTree { paths: violations });
        }
    }

    let git_err = |stage: &'static str, e: &dyn std::fmt::Display| GddToolError::Git {
        stage,
        detail: e.to_string(),
    };

    // (2) Target tree = HEAD tree + session paths' current disk bytes.
    //
    // F4 (sol r2): resolve HEAD ONCE and derive BOTH the base tree AND the commit
    // parent from that single `repo.head()` — closing the split-ref-read class. A
    // prior design read `head_tree_id_or_empty()` for the base and a SEPARATE
    // `repo.head()` for the parent; an external HEAD move between the two could
    // pair an H1-derived tree with an H2 parent, silently REVERTING H2's committed
    // content on commit. Deriving the base from the SAME commit the parent binds
    // makes the (tree, parent) pair coherent by construction. `repo.head()`
    // erroring is a corrupt/transient ref → fail LOUD (never a silent parentless
    // commit that detaches history); `Head::id() == None` is the legitimate UNBORN
    // case (a parentless first commit onto the empty tree).
    let head = repo.head().map_err(|e| git_err("head", &e))?;
    let parent = head.id().map(gix::Id::detach);
    let base = match parent {
        Some(id) => repo
            .find_commit(id)
            .map_err(|e| git_err("head_commit", &e))?
            .tree_id()
            .map_err(|e| git_err("head_tree", &e))?
            .detach(),
        None => repo
            .head_tree_id_or_empty()
            .map_err(|e| git_err("head_tree", &e))?
            .detach(),
    };
    let mut editor = repo.edit_tree(base).map_err(|e| git_err("edit_tree", &e))?;
    for sp in session_paths {
        match sp {
            // UPSERT: stage the live bytes. A read failure — INCLUDING NotFound —
            // is a LOUD `read` error, NEVER a silent tree removal: the drift gate
            // already confirmed this path exists + matches its `file_raw_hash`, so
            // an absence here is a raced external delete in the verify->stage
            // window, surfaced rather than laundered into a phantom
            // deletion of a file the session actually wrote.
            SessionPath::Upsert { rel, .. } => {
                let abs = workdir.join(rel.as_std_path());
                let bytes = std::fs::read(&abs).map_err(|e| git_err("read", &e))?;
                // Preserve the on-disk executable bit (git-add semantics): a
                // tracked 100755 file MUST stay executable in the tree, never be
                // silently down-graded to 100644 (a mode mutation of the trusted
                // repo — and a tree!=base flip that would break orphan-retry
                // idempotence for an otherwise-unchanged executable).
                let meta = std::fs::metadata(&abs).map_err(|e| git_err("metadata", &e))?;
                let blob = repo
                    .write_blob(&bytes)
                    .map_err(|e| git_err("write_blob", &e))?;
                editor
                    .upsert(rel.as_str(), disk_entry_kind(&meta), blob.detach())
                    .map_err(|e| git_err("upsert", &e))?;
            }
            // REMOVE (delete / move-source): drop from the tree UNCONDITIONALLY —
            // never re-`read` disk. A resurrected file at this path (external
            // recreate) must NOT be laundered back into the committed tree as an
            // upsert; the session's intent was removal.
            SessionPath::Remove { rel } => {
                editor
                    .remove(rel.as_str())
                    .map_err(|e| git_err("remove", &e))?;
            }
        }
    }
    let tree = editor
        .write()
        .map_err(|e| git_err("write_tree", &e))?
        .detach();

    // REUSE vs MINT is decided from the target tree BEFORE any git/index write, so
    // every pre-commit gate below runs with ZERO repository mutation. `reused_head`
    // rides out to the F5 promote discrimination (a reused hash's provenance is
    // unproven; a minted hash is content-unique).
    let reuse = parent.is_some() && tree == base;

    // (4a) ORPHAN/EXTERNAL-HEAD guard (sol MINOR), hoisted ABOVE the index refresh
    // (index-residue fix): minting a NEW commit onto a HEAD whose hash is NOT in the
    // artifact's `snapshot_versions` mapping — while RECORDED hashes exist — means
    // HEAD is an orphan (a prior commit whose promote failed, then further edits
    // moved the tree so the reuse retry can no longer catch it) or an external
    // commit; building on it would bury the unmapped commit forever (`as_of
    // git_hash:<orphan>` → GitHashNotFound). Fail LOUD; reconcile first.
    //
    // Keyed on `recorded_hashes` EMPTINESS, NOT mere mapping history (MAJOR
    // false-reject fix): a HASHLESS-only history (a graph-only D5c promote or an MCP
    // semver ingest, every row `git_hash: None`) has NO recorded hash to bury, so a
    // legitimate FIRST FILE commit onto a pre-existing external base must NOT be
    // rejected. Only a non-empty recorded-hash set arms the guard; the unborn /
    // parentless first commit is additionally exempt via the `parent` bind.
    //
    // Runs BEFORE `index_from_tree` so a REFUSED commit leaves the worktree index
    // UNMUTATED — no never-committed target tree left staged for a later manual
    // `git commit` to land outside Hylla.
    if !reuse
        && !mapping.recorded_hashes.is_empty()
        && let Some(parent_id) = parent
    {
        let ph = parent_id.to_string();
        if !mapping.recorded_hashes.contains(&ph) {
            return Err(GddToolError::UnmappedGitHead { head: ph });
        }
    }

    // (4-clock) Pre-commit CLOCK gate on the mint path, ALSO before the index
    // refresh so a pre-epoch clock rejects with ZERO index mutation. git time =
    // "<unix_secs> +0000"; a pre-epoch clock is a LOUD reject, never a
    // silently-coerced epoch-0 stamp.
    let mint_time = if reuse {
        None
    } else {
        let secs = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_err(|e| git_err("clock", &e))?
            .as_secs();
        Some(format!("{secs} +0000"))
    };

    // (5) Refresh the worktree index to the target tree BEFORE the commit (F10, sol
    // MAJOR): an index write that failed AFTER `commit_as` would leave an ORPHAN
    // commit (HEAD advanced) reported as a generic `index_write` error carrying NO
    // hash — `settle_reservations` then wrongly treats it as a pre-write failure and
    // RELEASES the TOFU reservation though git was mutated. Refreshing FIRST makes
    // any index failure strictly PRE-commit (HEAD unchanged ⇒ a clean pre-write
    // failure). All pre-commit gates above ALSO precede it, so a guard/clock reject
    // never mutates the index either. The refresh is NOT unconditional: it is gated
    // to the clean MINT path (`!allow_dirty && !reuse`, below) — F9 skips it under
    // `allow_dirty` (preserving unrelated staged content) and F6 skips it on the
    // REUSE path (no newly-minted commit to reflect; a blind `index_from_tree(base)`
    // there would DESTROY session-path staged content). A reuse/orphan-retry
    // crash-stale index is therefore left un-repaired here — a benign cosmetic trade
    // (git status reads dirty until the next clean op, see the F6 note below), NOT an
    // idempotent repair on every retry.
    //
    // F9 (sol MAJOR): under `allow_dirty`, a wholesale `index_from_tree` reset would
    // DISCARD an unrelated path's index-only (staged) content + flags — mutating
    // OUTSIDE the session set and breaking staging isolation. So the reset is taken
    // ONLY on the clean path, where the DirtyTree guard already proved no unrelated
    // staged content exists; under `allow_dirty` the index is left UNTOUCHED,
    // preserving any unrelated staged-only work. The session's own paths may then
    // read as staged until the next clean op — an accepted, benign trade under the
    // explicit dirty escape hatch, never a silent destruction of unrelated work.
    //
    // F6 (sol r2): the reset is ALSO gated on the MINT path (`!reuse`). On the
    // REUSE path (tree == base) NO commit is minted, so there is nothing newly
    // committed to reflect into the index — and a blind `index_from_tree(base)`
    // there would DESTROY a user's session-path staged content (e.g. an
    // edit-then-revert that returned the disk to committed bytes while the index
    // still holds a staged v2) BEFORE `run_gdd_commit` even decides the call is a
    // `NoOpSession` reject. The reuse/orphan-retry path leaving a crash-stale index
    // un-repaired is the same benign cosmetic trade (git status reads dirty until
    // the next clean op), never a silent destruction of staged work.
    // The FULL pre-call index state, captured BEFORE the target-tree refresh
    // overwrites it (sol r3 finding 6): a session-path edit may have STAGED content
    // the dirty guard exempts (e.g. HEAD `v1`, index-staged `v2`, disk `v3`). On a
    // `commit_as` failure the rollback must restore THIS exact state — not
    // HEAD `base`, which would DESTROY the user's staged `v2`. Captured only on the
    // clean MINT path (the sole path that refreshes the index).
    let mut pre_index = PreIndex::Absent;
    if !allow_dirty && !reuse {
        // sol r3 re-QA (finding 5): DISTINGUISH an absent index file from a DECODE/IO
        // fault (corrupt index, alloc-limit, bad checksum, unsupported content).
        // `open_index().ok()` collapsed BOTH to `None`, so a PRESENT-but-undecodable
        // index carrying staged `v2` silently became `None`; the `commit_as`-failure
        // rollback then ran `index_from_tree(base)` and DESTROYED the staged `v2`.
        //
        // sol r4 finding 3: an ABSENT index file must ALSO be distinguished from a
        // present one. The old `None` fallback minted a fresh index from `base` on
        // rollback — but a BORN repo with no `.git/index` (nothing ever staged) had
        // NO index pre-call, so minting one on rollback RESTORES PRESENCE where
        // ABSENCE was the truth (git status flips clean→"changes staged"). So the
        // absent case is captured as [`PreIndex::Absent`], and the rollback restores
        // absence by DELETING `.git/index`. This capture precedes ALL repo mutation,
        // so failing LOUD here aborts before any index/commit write.
        pre_index = match repo.open_index() {
            Ok(index) => PreIndex::Present(Box::new(index)),
            // Absent index file: restore-by-deletion on rollback (see `PreIndex`).
            Err(gix::worktree::open_index::Error::IndexFile(
                gix::index::file::init::Error::Io(io),
            )) if io.kind() == std::io::ErrorKind::NotFound => PreIndex::Absent,
            // Any decode/IO fault: refuse LOUD (pre-mutation), never proceed to a
            // base-tree rollback that would clobber undecodable staged content.
            Err(e) => return Err(git_err("open_index", &e)),
        };
        let mut index = repo
            .index_from_tree(&tree)
            .map_err(|e| git_err("index_from_tree", &e))?;
        index
            .write(gix::index::write::Options::default())
            .map_err(|e| git_err("index_write", &e))?;
    }

    // (3) Idempotent orphan-retry (`reuse`): the session is already committed if the
    // tree is unchanged — reuse HEAD's hash, never mint an empty commit.
    let (commit_hash, reused_head) = if reuse {
        (parent.expect("reuse ⇒ parent is Some").to_string(), true)
    } else {
        // (4) commit_as with the EXPLICIT signature (never commit() → gitconfig).
        let time = mint_time.expect("mint path computed a commit time");
        let sig = gix::actor::SignatureRef {
            name: identity.name.as_str().into(),
            email: identity.email.as_str().into(),
            time: &time,
        };
        let parents: Vec<gix::ObjectId> = parent.into_iter().collect();
        // F6: commit onto the CAPTURED full ref, never the dynamic literal "HEAD".
        let minted = repo
            .commit_as(sig, sig, commit_ref.as_str(), message, tree, parents)
            .map_err(|e| {
                // F5 (sol r2) + sol r3 finding 6: `commit_as` failed AFTER the index
                // was refreshed to the target `tree` (the F10 ordering keeps an
                // index failure strictly pre-commit). Restore the EXACT pre-call
                // index snapshot — preserving any staged session-path content the
                // dirty guard exempted — NOT HEAD `base` (which would destroy a
                // staged `v2`). Only the clean path refreshed the index
                // (`!allow_dirty`), so only it rolls back; under `allow_dirty` we
                // never touched the index.
                if !allow_dirty {
                    restore_index_best_effort(&repo, pre_index);
                }
                git_err("commit", &e)
            })?
            .detach()
            .to_string();
        (minted, false)
    };

    Ok(GitCommitOutcome {
        hash: commit_hash,
        reused_head,
    })
}

/// D7/D8 abandon leg: restores each session-touched worktree path to its
/// committed-HEAD state, returning the repo-relative paths acted on. Product
/// code NEVER shells out to git — the pipeline is in-process gix with
/// [`gix::open::Options::isolated`] (drops env-borne config / `GIT_*`
/// injection), so it never runs repo-config filter drivers.
///
/// Per path (both [`SessionPath::Upsert`] and [`SessionPath::Remove`] are
/// restored — a whole-file session leaves BOTH open-and-removed row kinds, and
/// abandon undoes ALL of them):
/// - PRESENT in the HEAD tree → overwrite disk with the committed blob's bytes
///   (creating parent dirs), restoring the executable bit from the tree entry
///   mode (git-add semantics; a committed `100755` stays executable). A HEAD
///   entry that is not a regular/executable blob (tree/symlink/submodule at a
///   session file path) is a corrupt/unexpected state → LOUD, never a silent
///   skip.
/// - ABSENT from HEAD (a session-CREATED file) → delete the disk file. A
///   `NotFound` on the delete is the desired end-state (already gone), swallowed;
///   any other IO error is LOUD.
///
/// HEAD is resolved via [`gix::Repository::head_tree_id_or_empty`], so an UNBORN
/// branch (no commits) yields the EMPTY tree — every session path is then absent
/// and restore = delete, exactly the "discard a first-ever session" case.
///
/// The git INDEX is deliberately NOT touched: the GDD edit legs write only the
/// worktree (bage never `git add`s — the commit leg's DirtyTree guard treats
/// session-created files as UNTRACKED), so the pre-session index already matches
/// HEAD for these paths; restoring disk bytes to HEAD leaves `git status` clean
/// WITHOUT a wholesale `index_from_tree` reset that would clobber unrelated
/// staged work (the same isolation the commit leg's F9 guard preserves).
///
/// # Errors
/// [`GddToolError::NotAGitRepo`] on a non-worktree root; [`GddToolError::Git`] on
/// any gix open/ref/tree/object failure or a worktree IO fault.
/// TRUE iff `abs`'s live disk state already EQUALS committed HEAD — the
/// crash-resume tolerance for [`HyllaServer::verify_abandon_undisturbed`]'s
/// UPSERT branch. `head` = the committed HEAD blob bytes (`None` = absent from
/// HEAD, i.e. a session-CREATED file). Matches when: live bytes present AND equal
/// `head`, OR live absent AND `head` absent (a session-created file a prior
/// abandon already deleted). A read IO error other than `NotFound` is LOUD (an
/// unverifiable path is never assumed restored).
fn abandon_live_matches_head(abs: &str, head: Option<&[u8]>) -> Result<bool, GddToolError> {
    match std::fs::read(abs) {
        Ok(live) => Ok(head == Some(live.as_slice())),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(head.is_none()),
        Err(e) => Err(GddToolError::Git {
            stage: "abandon_verify_live_read",
            detail: e.to_string(),
        }),
    }
}

fn git_restore_session(
    repo_path: &str,
    session_paths: &[SessionPath],
) -> Result<Vec<String>, GddToolError> {
    let repo = gix::open_opts(
        std::path::Path::new(repo_path),
        gix::open::Options::isolated(),
    )
    .map_err(|e| match e {
        gix::open::Error::NotARepository { .. } => GddToolError::NotAGitRepo {
            path: repo_path.to_string(),
        },
        other => GddToolError::Git {
            stage: "open",
            detail: other.to_string(),
        },
    })?;
    let workdir = repo
        .workdir()
        .ok_or_else(|| GddToolError::NotAGitRepo {
            path: repo_path.to_string(),
        })?
        .to_path_buf();
    let git_err = |stage: &'static str, e: &dyn std::fmt::Display| GddToolError::Git {
        stage,
        detail: e.to_string(),
    };

    // Committed-HEAD tree, resolved ONCE. `_or_empty` yields the EMPTY tree on an
    // unborn branch, so every session path is then absent (restore = delete).
    let head_tree_id = repo
        .head_tree_id_or_empty()
        .map_err(|e| git_err("head_tree", &e))?
        .detach();
    let head_tree = repo
        .find_tree(head_tree_id)
        .map_err(|e| git_err("find_tree", &e))?;

    let mut restored = Vec::with_capacity(session_paths.len());
    for sp in session_paths {
        let rel = sp.rel();
        let abs = workdir.join(rel.as_std_path());
        match head_tree
            .lookup_entry_by_path(rel.as_std_path())
            .map_err(|e| git_err("tree_lookup", &e))?
        {
            Some(entry) => {
                let mode = entry.mode();
                if !mode.is_blob() {
                    // A tree/symlink/submodule at a session FILE path — corrupt or
                    // externally-mutated HEAD; never silently skipped.
                    return Err(git_err(
                        "restore_kind",
                        &format!(
                            "HEAD entry for {rel} is {} (not a regular blob)",
                            mode.as_str()
                        ),
                    ));
                }
                let bytes = entry
                    .object()
                    .map_err(|e| git_err("tree_object", &e))?
                    .into_blob()
                    .take_data();
                if let Some(parent) = abs.parent() {
                    std::fs::create_dir_all(parent).map_err(|e| git_err("restore_mkdir", &e))?;
                }
                std::fs::write(&abs, &bytes).map_err(|e| git_err("restore_write", &e))?;
                restore_exec_bit(&abs, mode.is_executable())
                    .map_err(|e| git_err("restore_perm", &e))?;
            }
            None => match std::fs::remove_file(&abs) {
                Ok(()) => {}
                // Already gone = the desired restore-to-HEAD end-state.
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
                Err(e) => return Err(git_err("restore_remove", &e)),
            },
        }
        restored.push(rel.to_string());
    }
    Ok(restored)
}

/// Restores a restored file's executable bit to match the committed HEAD tree
/// entry (`exec == true` ⇒ any user execute bit). Unix-only: git tracks a single
/// executable flag, so only the owner-exec bit is meaningfully mirrored; non-unix
/// hosts have no mode bits, so this is a no-op there.
#[cfg(unix)]
fn restore_exec_bit(abs: &std::path::Path, exec: bool) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    let mut perms = std::fs::metadata(abs)?.permissions();
    let mode = perms.mode();
    let next = if exec { mode | 0o111 } else { mode & !0o111 };
    if next != mode {
        perms.set_mode(next);
        std::fs::set_permissions(abs, perms)?;
    }
    Ok(())
}

/// Non-unix fallback: no mode bits to restore.
#[cfg(not(unix))]
fn restore_exec_bit(_abs: &std::path::Path, _exec: bool) -> std::io::Result<()> {
    Ok(())
}

/// Pre-`commit_as` index state captured on the clean-mint path, so a failed
/// commit restores the EXACT prior state (sol r3 finding 6 + sol r4 finding 3).
///
/// - [`PreIndex::Present`] — an index file existed: written back VERBATIM,
///   restoring dirty-guard-exempt session-path staged content (a staged `v2`).
/// - [`PreIndex::Absent`] — NO `.git/index` existed pre-call (unborn repo, or a
///   born repo that never staged): restored by DELETING any minted index so
///   ABSENCE (git status clean) is preserved, never a fresh base-tree index that
///   flips the worktree to "changes staged".
enum PreIndex {
    /// The decoded pre-call index snapshot (boxed — `gix::index::File` is large,
    /// and the `Absent` variant carries nothing).
    Present(Box<gix::index::File>),
    /// No index file existed before the refresh.
    Absent,
}

/// F5 (sol r2) + sol r3 finding 6 + sol r4 finding 3 best-effort index restore
/// after a FAILED `commit_as`, undoing the pre-commit `index_from_tree(target)`
/// refresh so no never-committed session tree stays staged for a later manual
/// `git commit` outside Hylla.
///
/// [`PreIndex::Present`] writes the snapshot back VERBATIM — restoring the EXACT
/// staged state, including session-path content the dirty guard exempted (a
/// staged `v2`), which a `base`-tree restore would DESTROY. [`PreIndex::Absent`]
/// DELETES `.git/index` — the refresh minted an index where none existed, and
/// restoring absence (not a base-tree index) keeps git status clean. Any gix/IO
/// fault is DELIBERATELY swallowed: the caller's `commit_as` error is the real
/// failure to surface; a secondary index-restore fault has nothing to add and
/// masking the commit error behind it would only obscure the root cause. A
/// missing file on the delete is itself the desired end-state (absence).
fn restore_index_best_effort(repo: &gix::Repository, pre_index: PreIndex) {
    match pre_index {
        PreIndex::Present(mut index) => {
            let _ = index.write(gix::index::write::Options::default());
        }
        PreIndex::Absent => {
            // Restore absence: remove the index the refresh minted. NotFound is the
            // goal state, so any error (incl. already-absent) is swallowed.
            let _ = std::fs::remove_file(repo.index_path());
        }
    }
}

/// The tree [`gix::object::tree::EntryKind`] for a regular file staged from
/// `meta`: `BlobExecutable` when any unix execute bit is set (git-add
/// semantics), else `Blob`. Non-unix hosts have no mode bits → always `Blob`.
/// GDD sessions edit regular files (bage never targets symlinks), so `Link` is
/// deliberately out of scope here.
#[cfg(unix)]
fn disk_entry_kind(meta: &std::fs::Metadata) -> gix::object::tree::EntryKind {
    use std::os::unix::fs::PermissionsExt;
    if meta.permissions().mode() & 0o111 != 0 {
        gix::object::tree::EntryKind::BlobExecutable
    } else {
        gix::object::tree::EntryKind::Blob
    }
}

/// Non-unix fallback: no mode bits, so every staged file is a plain `Blob`.
#[cfg(not(unix))]
fn disk_entry_kind(_meta: &std::fs::Metadata) -> gix::object::tree::EntryKind {
    gix::object::tree::EntryKind::Blob
}

// L2 (DL-40) grammar-load-failure half — DROPPED, documented per orch ruling.
//
// The ratified L2 gate had TWO refusal triggers: (1) a REGISTERED code language
// whose grammar fails to LOAD at runtime, and (2) a code language with no
// configured LSP. Half (1) has NO reachable trigger against bage v0.8.4
// (`b05bc2b`): its default `parser::Adapter::new` (parser.rs:304-328) STATICALLY
// compiles all 20 non-`Text` grammars from the tree-sitter grammar crates, and
// `Adapter::language` (parser.rs:335) is a PRIVATE, infallible `HashMap` lookup
// that returns `Some` for every registered language. The only load-failure
// surface (`ParseError::UnsupportedLang`/`SetLanguage`, parser.rs:258-261) fires
// ONLY at PARSE time and never for a registered language under the default
// adapter; bage exposes NO public pre-flight "is grammar X loadable" probe.
// A gate half with no reachable trigger is dead code, so it is dropped: the L2
// gate is the LSP half alone ([`HyllaServer::lsp_gate`]). If bage later adds a
// fallible grammar-registry surface, re-introduce the load probe here.

/// Classifies a path to the graph file-node `kind` a whole-file leg mints:
/// Markdown/plain-text → `doc.File`, everything with a code/config grammar →
/// `file.Source`. Uses bage's own total [`Lang::for_path`] so the split matches
/// the parse floor that will reingest the file's structure later (G3).
fn file_node_kind(path: &str) -> &'static str {
    if matches!(Lang::for_path(path), Lang::Markdown | Lang::Text) {
        "doc.File"
    } else {
        hylla_model::node::SOURCE_FILE_KIND
    }
}

/// The GDD grammar class governing the L2 LSP refusal matrix (DL-60 fork 8):
/// `code` = grammar **+ LSP** · `config` = grammar-**only** · `docs` = **exempt**.
/// Distinct from [`file_node_kind`]'s doc/code NODE split: a config grammar mints
/// a `file.Source` structural node yet is LSP-EXEMPT here.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum GrammarClass {
    /// Prose whole-file (`Markdown`/`Text`) — no structure, no server: EXEMPT.
    Doc,
    /// Data/build-manifest grammar (`Json`/`Yaml`/`Toml`/`Xml`/`Makefile`) —
    /// structural parse via bage, NO language server required: grammar-only,
    /// EXEMPT from [`HyllaServer::lsp_gate`].
    Config,
    /// Genuine programming/markup language served by the GDD-IDE stack — grammar
    /// AND a configured LSP required (fail-closed when unregistered).
    Code,
}

/// Classifies a path into its [`GrammarClass`] via bage's total
/// [`Lang::for_path`]. `Config` is enumerated EXPLICITLY (not "everything
/// non-code") so a NEW bage grammar defaults to `Code` — fail-closed: an
/// unclassified language errs toward REQUIRING a server, never toward silently
/// skipping the gate. `Json`/`Yaml`/`Toml`/`Xml` are data-serialization formats
/// and `Makefile` a build manifest — all parse structurally through bage but have
/// no de-facto editing language server, so they edit grammar-only (DL-60 fork 8).
fn grammar_class(path: &str) -> GrammarClass {
    match Lang::for_path(path) {
        Lang::Markdown | Lang::Text => GrammarClass::Doc,
        Lang::Json | Lang::Yaml | Lang::Toml | Lang::Xml | Lang::Makefile => GrammarClass::Config,
        _ => GrammarClass::Code,
    }
}

/// The file node's `name`: the path's final component, or the whole path when
/// it has none.
fn file_node_name(path: &str) -> String {
    Utf8Path::new(path)
        .file_name()
        .map(str::to_string)
        .unwrap_or_else(|| path.to_string())
}

/// Builds a whole-file [`Locator`] from a whole-file [`EditResult`] (the shape
/// bage returns for create / move-destination: `changed_start == 0`,
/// `changed_end == len`). Hash strings route their parse failure through
/// [`ReingestError`] so this crate keeps one hash-error path.
fn whole_file_locator_from(edit: &EditResult) -> Result<Locator, GddToolError> {
    let hh = |s: &str| HashHex::parse(s).map_err(|e| GddToolError::Reingest(e.into()));
    let locator = Locator {
        file_path: Utf8PathBuf::from(edit.path.as_str()),
        start_byte: edit.changed_start as u64,
        end_byte: edit.changed_end as u64,
        start_line: edit.new_start_line as u32,
        start_col: 0,
        end_line: edit.new_end_line as u32,
        end_col: 0,
        region_hash: hh(edit.new_region_hash.as_str())?,
        file_raw_hash: hh(edit.new_file_raw_hash.as_str())?,
        file_norm_hash: hh(edit.new_file_norm_hash.as_str())?,
    };
    locator
        .validate()
        .map_err(|e| GddToolError::Reingest(e.into()))?;
    Ok(locator)
}

/// Maps an [`Storage::advance_working_set`] failure into the tool's typed error:
/// a working-band CAS drift keeps its branchable [`GddToolError::WorkingAdvance`]
/// (`id` + `conflict` — incl. `AlreadyOpen` for an open-leg clobber the caller
/// re-resolves against), every other storage failure stays opaque
/// [`GddToolError::Storage`]. One place so the three legs that drive
/// `advance_working_set` (edit_region fold, create, move) branch identically.
///
/// [`Storage::advance_working_set`]: hylla_storage::Storage::advance_working_set
fn map_working_set_err(e: StorageError) -> GddToolError {
    match e {
        StorageError::WorkingAdvance { id, conflict } => {
            GddToolError::WorkingAdvance { id, conflict }
        }
        StorageError::WorkingEdgeAdvance {
            from,
            to,
            edge_family,
            relation_kind,
            conflict,
        } => GddToolError::WorkingEdge {
            from,
            to,
            edge_family,
            relation_kind,
            conflict,
        },
        other => GddToolError::Storage(other),
    }
}

/// A whole-file leg's [`GraphEditOutput`] over the minted/relocated node and
/// its whole-file [`EditResult`].
fn whole_file_output(node_id: NodeId, edit: &EditResult) -> GraphEditOutput {
    GraphEditOutput {
        node_id: node_id.to_string(),
        path: edit.path.clone(),
        changed_start: edit.changed_start as u64,
        changed_end: edit.changed_end as u64,
        new_region_hash: edit.new_region_hash.clone(),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use hylla_model::{
        ChangeSet, HashHex, Locator, Node as ModelNode, NodeCore, NodeId, NodeIdBuilder,
        SnapshotPredicate, SnapshotWindow,
    };
    use hylla_settings::{SettingsDb, TrustKind};
    use hylla_storage_sqlite::SqliteStorage;
    // These checkouts start without a git commit. Their first full ingest has
    // no git coordinate and uses ingest count 1, independently of GDD bands.
    fn fixture_position() -> IngestPosition {
        IngestPosition {
            release: hylla_model::ReleasePosition {
                scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
                value: 1 << 42,
                draft: false,
            },
            git: None,
            snapshot: hylla_model::IngestCount::try_from(1).unwrap(),
        }
    }

    fn fixture_axes() -> AxisWindows {
        AxisWindows::open(fixture_position()).unwrap()
    }

    /// Publish an empty full-ingest image before seeding committed or working
    /// rows. Only the ingest publication boundary can establish an exact base.
    async fn publish_fixture_base(
        storage: &dyn hylla_storage::Storage,
        artifact: &ArtifactRef,
    ) -> Snapshot {
        publish_fixture_image(storage, artifact, hylla_storage::IngestGit::Gitless).await
    }

    async fn publish_fixture_image(
        storage: &dyn hylla_storage::Storage,
        artifact: &ArtifactRef,
        git: hylla_storage::IngestGit,
    ) -> Snapshot {
        publish_fixture_image_at(storage, artifact, git, Snapshot::committed(1).unwrap()).await
    }

    async fn publish_fixture_image_at(
        storage: &dyn hylla_storage::Storage,
        artifact: &ArtifactRef,
        git: hylla_storage::IngestGit,
        candidate: Snapshot,
    ) -> Snapshot {
        use hylla_storage::{
            IngestCandidateApply, IngestDigest, IngestFinalize, IngestPositionRequest,
        };
        let request = IngestPositionRequest {
            scheme: hylla_model::ReleaseAxisScheme::SemverBitpack,
            release: Some(1 << 42),
            git,
        };
        let position = storage
            .ingest_producer_state(artifact)
            .await
            .unwrap()
            .resolve(&request)
            .unwrap()
            .position;
        assert_eq!(position.snapshot, fixture_position().snapshot);
        let mapping = match &request.git {
            hylla_storage::IngestGit::Tip { hash, .. } => Some(hylla_storage::SnapshotVersion {
                snapshot: candidate,
                version: Some(hylla_model::ReleaseStamp::semver(
                    hylla_model::Version::from_raw(position.release.value),
                )),
                label: None,
                git_hash: Some(hash.clone()),
            }),
            hylla_storage::IngestGit::Gitless => None,
        };
        let digest = IngestDigest::new("a".repeat(64)).unwrap();
        storage
            .apply_ingest_candidate(IngestCandidateApply {
                position_request: request,
                artifact: artifact.clone(),
                expected_base: None,
                expected_mutation_epoch: 0,
                candidate,
                publication_mapping: mapping.clone(),
                request_digest: digest.clone(),
                write_digest: IngestDigest::new("b".repeat(64)).unwrap(),
                changes: ChangeSet {
                    scope: Scope::Artifact(artifact.clone()),
                    position,
                    nodes: vec![],
                    edges: vec![],
                    evict_file_paths: vec![],
                },
                retained_summary_invalidations: vec![],
                embeddings: vec![],
                payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
                receipt_seed: vec![1],
            })
            .await
            .unwrap();
        storage
            .finalize_ingest_candidate(IngestFinalize {
                artifact: artifact.clone(),
                candidate,
                publication_mapping: mapping,
                request_digest: digest,
                payload_version: hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
                result_receipt: vec![2],
                split_label: None,
                structural_only: true,
            })
            .await
            .unwrap();
        candidate
    }
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::{ScopeBinding, TrustGate};

    /// A [`TrustGate`] that trusts the CANONICALIZED system temp dir, so every
    /// gdd test's `tempfile::tempdir()` path resolves `Trusted` through the T2
    /// gate (the trusted-repo pass-through, DL-1). Canonicalized on the STORED
    /// side too so the macOS `/var`→`/private/var` symlink matches the tool's
    /// own canonicalized query.
    ///
    /// L2 (DL-40): ALSO registers L1 LSP rows for the code languages the fixtures
    /// exercise (`go`, `rust`) so a code-language write leg passes the post-trust
    /// `lsp_gate`. `python` is deliberately LEFT UNREGISTERED — the refusal tests
    /// drive a `.py` target to prove the fail-closed miss.
    async fn temp_trust() -> TrustGate {
        TrustGate::new(temp_trust_db().await)
    }

    /// The same settings.db [`temp_trust`] rides, handed back OPEN so a test can
    /// also seed the artifact-root row the relative-locator legs read.
    async fn temp_trust_db() -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("settings db");
        let canon = std::fs::canonicalize(std::env::temp_dir()).expect("canonicalize temp dir");
        let utf8 = Utf8PathBuf::from_path_buf(canon).expect("utf8 temp dir");
        db.trust_set(&utf8, TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("trust temp dir");
        seed_fixture_lsps(&db).await;
        db
    }

    /// L2 (DL-40): registers L1 LSP rows for the code languages the GDD fixtures
    /// exercise (`go`, `rust`, `bash` for the `run.sh` executable-bit fixture) so a
    /// trusted code-language write leg passes the post-trust `lsp_gate`. `python` is
    /// deliberately LEFT UNREGISTERED — the refusal tests drive a `.py` target to
    /// prove the fail-closed miss. Shared by every test that wires a trust DB
    /// feeding a code write leg.
    async fn seed_fixture_lsps(db: &SettingsDb) {
        for language in ["go", "rust", "bash"] {
            db.lsp_set(&hylla_settings::LspServer {
                language: language.into(),
                command: "srv".into(),
                args: vec![],
                root_markers: None,
                install_hint: None,
            })
            .await
            .expect("register fixture lsp");
        }
    }

    /// A [`TrustGate`] over an EMPTY trust table: every path resolves `Unknown`
    /// — the headless-agent refusal path (DL-1/DL-10).
    async fn empty_trust() -> TrustGate {
        TrustGate::new(SettingsDb::open_in_memory().await.expect("settings db"))
    }

    // A real bage-parity fixture: these hash literals were computed by
    // running bage's own `hashing::raw_hash`/`hashing::norm_hash` and
    // `region::hash_region` against SRC (see the scratch calc this build
    // unit ran) — not invented — so `Coordinator::apply_edit`'s live
    // region-resolution actually sees an `Exact` match, not a manufactured
    // pass.
    const SRC: &str = "package main\n\nfunc a() {}\n\nfunc b() {}\n";
    const REGION_HASH: &str = "b8319f66293ccfe6";
    const RAW_HASH: &str = "94efd0ddfbb3e95f";
    const NORM_HASH: &str = "94efd0ddfbb3e95f";
    const START_BYTE: u64 = 14;
    const END_BYTE: u64 = 25;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/hylla-io/mcp-gdd-fixture", "main").unwrap()
    }

    fn locator(path: &str) -> Locator {
        Locator {
            file_path: path.into(),
            start_byte: START_BYTE,
            end_byte: END_BYTE,
            start_line: 3,
            start_col: 0,
            end_line: 3,
            end_col: 0,
            region_hash: HashHex::parse(REGION_HASH).unwrap(),
            file_raw_hash: HashHex::parse(RAW_HASH).unwrap(),
            file_norm_hash: HashHex::parse(NORM_HASH).unwrap(),
        }
    }

    fn node(id: NodeId, scope: Scope, path: &str, kind: &str) -> ModelNode {
        ModelNode {
            core: NodeCore {
                id,
                scope,
                kind: kind.into(),
                name: "a".into(),
                locator: Some(locator(path)),
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            axes: fixture_axes(),
            enrichment: None,
        }
    }

    async fn server_with(node: ModelNode, scope: Scope, binding: ScopeBinding) -> HyllaServer {
        server_with_base(node, scope, binding, hylla_storage::IngestGit::Gitless).await
    }

    async fn server_with_base(
        node: ModelNode,
        scope: Scope,
        binding: ScopeBinding,
        git: hylla_storage::IngestGit,
    ) -> HyllaServer {
        server_with_base_at(node, scope, binding, git, Snapshot::committed(1).unwrap()).await
    }

    async fn server_with_base_at(
        mut node: ModelNode,
        scope: Scope,
        binding: ScopeBinding,
        git: hylla_storage::IngestGit,
        candidate: Snapshot,
    ) -> HyllaServer {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let Scope::Artifact(artifact) = &scope else {
            panic!("GDD fixture needs an artifact scope");
        };
        publish_fixture_image_at(&storage, artifact, git, candidate).await;
        let position = storage.ingest_producer_state(artifact).await.unwrap();
        let hylla_storage::IngestProducerState::Published(provenance) = position else {
            panic!("fixture image was not published");
        };
        node.axes = AxisWindows::open(provenance.position).unwrap();
        storage
            .apply(ChangeSet {
                position: provenance.position,
                scope,
                evict_file_paths: Vec::new(),
                nodes: vec![node],
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        HyllaServer::new(binding, Arc::new(storage)).with_trust(temp_trust().await)
    }

    /// Records `dir` as `artifact`'s checkout in the server's own settings.db, the
    /// row ingest writes, so the file legs can resolve root-relative paths.
    async fn record_root(server: &HyllaServer, artifact: &ArtifactRef, dir: &std::path::Path) {
        let root = Utf8PathBuf::from_path_buf(std::fs::canonicalize(dir).expect("canonicalize"))
            .expect("utf8 root");
        server
            .trust()
            .expect("a file leg test wires a settings.db")
            .db
            .artifact_root_set(
                artifact.artifact_id.as_str(),
                artifact.branch.as_str(),
                &root,
            )
            .await
            .expect("record artifact root");
    }

    /// The load-bearing acceptance behavior: an `edit_region` edit
    /// prepares/commits through the tool AND the graph reflects it in the
    /// same call — the live file's bytes change, and the reingested node's
    /// locator carries the new region_hash.
    //
    // Every test in this module is prefixed `tools_gdd_` (a real, applies-
    // to-the-whole-module naming convention, not a per-test dodge): this
    // build unit's acceptance command is `cargo nextest run -p hylla-mcp
    // tools_gdd`, and the prefix is how that substring filter actually
    // selects EVERY test this module owns — including the out-of-scope
    // reject below — since nextest matches against `tools::gdd::tests::<fn>`
    // and the module path's `::` separators never spell the literal string
    // on their own.
    #[tokio::test]
    async fn tools_gdd_edit_region_prepares_commits_and_the_graph_reflects_it() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        // Seeded committed (band-0, `Snapshot::new(1)`); `apply` rejects a true
        // working row, so the row starts committed and the FIRST edit close+mints
        // its working successor (DL-71 first-edit leg).
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;
        let wal = server
            .ephemeral_wal
            .as_ref()
            .expect("owned WAL")
            .path()
            .to_path_buf();

        let out = server
            .run_graph_edit(GraphEditParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                leg: GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            })
            .await
            .expect("graph edit");

        assert_eq!(out.node_id, id.to_string());
        let live = std::fs::read_to_string(&path).unwrap();
        assert!(live.contains("func a() { return }"), "{live}");
        assert_ne!(
            out.new_region_hash, REGION_HASH,
            "region_hash actually changed"
        );

        let updated = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            updated.core.locator.as_ref().unwrap().region_hash.as_str(),
            out.new_region_hash,
            "the graph's own locator reflects the landed edit"
        );
        // The committed row (band 0) takes the FIRST-EDIT leg: it closes at the
        // working band and mints its working successor working(1, 1) — never an
        // in-place mutation of committed content, never a committed mint.
        assert_eq!(
            updated.version.version_start,
            Snapshot::working(1, 1).unwrap()
        );
        assert!(updated.version.version_start.is_working());
        assert!(wal.is_dir(), "the live server owns its WAL");
        drop(server);
        assert!(!wal.exists(), "leaked WAL: {}", wal.display());
    }

    /// Seeds ONE node carrying a ROOT-RELATIVE locator plus the `artifact_roots`
    /// row naming the checkout it resolves against, in a temp dir holding
    /// `main.go`. Returns the server, the scope, the node id and the root.
    /// What the relative-locator fixture wires behind the server: the checkout
    /// row present, the row absent, or no settings.db at all.
    #[derive(Clone, Copy)]
    enum RootSeed {
        Recorded,
        RowAbsent,
        NoStore,
    }

    async fn relative_locator_server(
        seed: RootSeed,
        dir: &std::path::Path,
    ) -> (HyllaServer, Scope, NodeId, Utf8PathBuf) {
        let root = Utf8PathBuf::from_path_buf(std::fs::canonicalize(dir).expect("canonicalize"))
            .expect("utf8 root");
        std::fs::write(root.join("main.go"), SRC).unwrap();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), "main.go", "code.Function");

        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        publish_fixture_base(&storage, &self::artifact()).await;
        storage
            .apply(ChangeSet {
                position: fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![n],
                edges: Vec::new(),
            })
            .await
            .expect("apply");

        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));
        let server = match seed {
            RootSeed::NoStore => server,
            RootSeed::RowAbsent => server.with_trust(TrustGate::new(temp_trust_db().await)),
            RootSeed::Recorded => {
                let db = temp_trust_db().await;
                db.artifact_root_set(
                    artifact.artifact_id.as_str(),
                    artifact.branch.as_str(),
                    &root,
                )
                .await
                .expect("record artifact root");
                server.with_trust(TrustGate::new(db))
            }
        };
        (server, scope, id, root)
    }

    /// The DL-348 item 4 shape end to end: the graph holds a ROOT-RELATIVE
    /// locator, the recorded checkout is what turns it into a file, and what
    /// comes back out is the relative path again — never the checkout root.
    ///
    /// Every other test in this module seeds an ABSOLUTE locator, so without
    /// this one the relative branch of [`HyllaServer::locate_on_disk`] ships
    /// unexecuted.
    #[tokio::test]
    async fn tools_gdd_edit_region_resolves_a_root_relative_locator() {
        let dir = tempfile::tempdir().unwrap();
        let (server, scope, id, root) =
            relative_locator_server(RootSeed::Recorded, dir.path()).await;
        let artifact = artifact();

        let out = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            ))
            .await
            .expect("graph edit over a root-relative locator");

        assert_eq!(
            out.path, "main.go",
            "the result path stays in graph terms, never the checkout root"
        );
        let live = std::fs::read_to_string(root.join("main.go")).unwrap();
        assert!(live.contains("func a() { return }"), "{live}");
        let updated = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            updated.core.locator.as_ref().unwrap().file_path.as_str(),
            "main.go",
            "the re-ingested locator stays root-relative"
        );
    }

    /// `hylla_gdd_read` answers in the SAME terms as `edit_region`: the graph's
    /// root-relative path, never the checkout root it resolved the bytes
    /// through. An agent that reads then edits must see one name for one file,
    /// and `edit_region` does not accept an absolute one.
    #[tokio::test]
    async fn tools_gdd_read_answers_the_root_relative_path() {
        let dir = tempfile::tempdir().unwrap();
        let (server, _scope, id, root) =
            relative_locator_server(RootSeed::Recorded, dir.path()).await;

        let read = server
            .run_gdd_read(read_params(&artifact(), &id.to_string()))
            .await
            .expect("read over a root-relative locator");

        assert_eq!(
            read.path.as_deref(),
            Some("main.go"),
            "the read path stays in graph terms"
        );
        assert!(
            !read
                .path
                .as_deref()
                .unwrap_or_default()
                .contains(root.as_str()),
            "the checkout root {root} leaked into the read output"
        );
        assert_eq!(read.text, SRC[START_BYTE as usize..END_BYTE as usize]);
    }

    /// A relative locator with NO recorded checkout refuses by name rather than
    /// resolving against whatever `cwd` this process happens to hold.
    #[tokio::test]
    async fn tools_gdd_relative_locator_without_a_recorded_root_refuses() {
        let dir = tempfile::tempdir().unwrap();
        let (server, _scope, id, _root) =
            relative_locator_server(RootSeed::RowAbsent, dir.path()).await;
        let err = server
            .run_graph_edit(params(
                &artifact(),
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            ))
            .await
            .expect_err("no artifact_roots row must refuse");
        assert!(
            matches!(err, GddToolError::ArtifactRootUnknown { .. }),
            "expected ArtifactRootUnknown, got {err:?}"
        );
    }

    /// An absent settings.db is a MISSING STORE, not a missing row: telling the
    /// operator to re-ingest would name a fix that cannot work, because there is
    /// nowhere for the ingest to put the row either.
    #[tokio::test]
    async fn tools_gdd_relative_locator_without_settings_names_the_missing_store() {
        let dir = tempfile::tempdir().unwrap();
        let (server, _scope, id, _root) =
            relative_locator_server(RootSeed::NoStore, dir.path()).await;
        let err = server
            .run_graph_edit(params(
                &artifact(),
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            ))
            .await
            .expect_err("no settings.db must refuse");
        assert!(
            matches!(err, GddToolError::ArtifactRootStoreUnavailable { .. }),
            "expected ArtifactRootStoreUnavailable, got {err:?}"
        );
    }

    /// `relativize_to_workdir` must NOT hand a relative locator to
    /// `canonicalize`, which resolves against the SERVING PROCESS'S `cwd`: a cwd
    /// holding the same relative path yields an unrelated absolute path the
    /// commit leg would stage from the wrong tree.
    #[test]
    fn tools_gdd_relativize_leaves_a_relative_locator_alone() {
        // Positive control on the instrument: the input must actually resolve
        // under `cwd`, or the cwd-dependent branch is never reached and this
        // test would pass on a no-op.
        assert!(
            std::path::Path::new("Cargo.toml").exists(),
            "precondition: this test's cwd holds Cargo.toml"
        );
        let rel = relativize_to_workdir(
            std::path::Path::new("/nowhere/this/is/not/the/cwd"),
            Utf8Path::new("Cargo.toml"),
        )
        .expect("relativize");
        assert_eq!(
            rel,
            Utf8PathBuf::from("Cargo.toml"),
            "a relative locator is already repo-relative"
        );
    }

    /// The file legs take the path the way the graph holds it. A create lands
    /// under the recorded checkout, and the id, the stored locator and the answer
    /// all carry the relative path — the same id ingest mints for that file.
    #[tokio::test]
    async fn tools_gdd_file_legs_take_and_answer_root_relative_paths() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("pkg")).unwrap();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let server = empty_server(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;

        let out = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: "pkg/new.go".into(),
                    content: SRC.into(),
                },
            ))
            .await
            .expect("root-relative create");
        let id = NodeIdBuilder::new(&artifact).segment("pkg/new.go").build();
        assert_eq!(out.node_id, id.to_string());
        assert_eq!(out.path, "pkg/new.go");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("pkg/new.go")).unwrap(),
            SRC,
            "bytes land under the recorded checkout, never under cwd"
        );
        let minted = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            minted.core.locator.as_ref().unwrap().file_path.as_str(),
            "pkg/new.go",
            "the stored locator carries no machine path"
        );

        let moved = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::MoveFile {
                    from: "pkg/new.go".into(),
                    to: "moved.go".into(),
                    expected_raw_hash: RAW_HASH.into(),
                },
            ))
            .await
            .expect("root-relative move");
        assert_eq!(moved.path, "moved.go");
        let to_id = NodeIdBuilder::new(&artifact).segment("moved.go").build();
        let dest = server.storage().get_node(&scope, &to_id).await.unwrap();
        assert_eq!(
            dest.core.locator.as_ref().unwrap().file_path.as_str(),
            "moved.go"
        );

        let deleted = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: "moved.go".into(),
                    expected_raw_hash: RAW_HASH.into(),
                },
            ))
            .await
            .expect("root-relative delete");
        assert_eq!(deleted.path, "moved.go");
        assert!(!dir.path().join("moved.go").exists(), "delete unlinked");
        assert!(
            server.storage().get_node(&scope, &to_id).await.is_err(),
            "delete found and closed the node the relative path names"
        );
    }

    /// Every spelling of one file mints one id, so a caller cannot open a second
    /// graph row over a file by writing its path differently.
    #[test]
    fn tools_gdd_root_relative_normalizes_to_one_spelling() {
        for raw in [
            "pkg/a.go",
            "./pkg/a.go",
            "pkg//a.go",
            "pkg/./a.go",
            "pkg/a.go/",
        ] {
            assert_eq!(
                root_relative(raw).expect(raw),
                Utf8PathBuf::from("pkg/a.go"),
                "{raw:?}"
            );
        }
    }

    /// An absolute path, `..`, the root itself or an empty path is refused on
    /// every file leg before anything is read or written — whether or not it
    /// would land inside the root, because an absolute id is exactly what the
    /// graph must never hold.
    #[tokio::test]
    async fn tools_gdd_file_legs_refuse_paths_that_are_not_root_relative() {
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("main.go");
        std::fs::write(&existing, SRC).unwrap();
        let abs_inside = existing.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let server = empty_server(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;

        let bad = [
            abs_inside.clone(),
            "../escape.go".to_string(),
            "pkg/../main.go".to_string(),
            ".".to_string(),
            String::new(),
        ];
        for path in &bad {
            let legs = [
                GraphEditLeg::CreateFile {
                    path: path.clone(),
                    content: SRC.into(),
                },
                GraphEditLeg::DeleteFile {
                    path: path.clone(),
                    expected_raw_hash: RAW_HASH.into(),
                },
                GraphEditLeg::MoveFile {
                    from: path.clone(),
                    to: "dest.go".into(),
                    expected_raw_hash: RAW_HASH.into(),
                },
                GraphEditLeg::MoveFile {
                    from: "main.go".into(),
                    to: path.clone(),
                    expected_raw_hash: RAW_HASH.into(),
                },
            ];
            for leg in legs {
                let err = server
                    .run_graph_edit(params(&artifact, leg))
                    .await
                    .expect_err("a non-root-relative path must refuse");
                assert!(
                    matches!(err, GddToolError::PathNotRootRelative { .. }),
                    "{path:?}: expected PathNotRootRelative, got {err:?}"
                );
            }
        }
        assert_eq!(std::fs::read_to_string(&existing).unwrap(), SRC);
        assert!(!dir.path().join("dest.go").exists(), "nothing moved");
        assert!(
            !dir.path().parent().unwrap().join("escape.go").exists(),
            "nothing escaped"
        );
        assert!(scope_is_empty(&server, &scope).await, "no row staged");
        let tag = rmcp::ErrorData::from(GddToolError::PathNotRootRelative {
            path: "/x".into(),
            reason: "it is absolute",
        })
        .data
        .expect("machine tag");
        assert_eq!(tag["hylla_error"], "path_not_root_relative");
    }

    /// Every file leg refuses an env path (DL-405, DL-408) — `.env`, `*.env`
    /// or `.env.*`, named directly, in another case, or reached through a
    /// symlink — before anything is written: no file, no graph row.
    /// `.env.example` is created.
    #[tokio::test]
    async fn tools_gdd_file_legs_refuse_a_env_path_and_write_nothing() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::write(dir.path().join("main.go"), SRC).unwrap();
        std::fs::write(dir.path().join(".env"), "KEY=secret\n").unwrap();
        #[cfg(unix)]
        std::os::unix::fs::symlink(dir.path().join(".env"), dir.path().join("vars.go")).unwrap();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let server = empty_server(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;

        let mut legs = vec![
            GraphEditLeg::CreateFile {
                path: "svc/.env".into(),
                content: "KEY=secret\n".into(),
            },
            GraphEditLeg::CreateFile {
                path: ".ENV".into(),
                content: "KEY=secret\n".into(),
            },
            GraphEditLeg::CreateFile {
                path: "prod.env".into(),
                content: "KEY=secret\n".into(),
            },
            GraphEditLeg::CreateFile {
                path: "svc/app.ENV".into(),
                content: "KEY=secret\n".into(),
            },
            GraphEditLeg::CreateFile {
                path: ".env.local".into(),
                content: "KEY=secret\n".into(),
            },
            GraphEditLeg::CreateFile {
                path: "svc/.ENV.Production".into(),
                content: "KEY=secret\n".into(),
            },
            GraphEditLeg::MoveFile {
                from: "main.go".into(),
                to: ".env.staging".into(),
                expected_raw_hash: RAW_HASH.into(),
            },
            GraphEditLeg::DeleteFile {
                path: ".env".into(),
                expected_raw_hash: RAW_HASH.into(),
            },
            GraphEditLeg::MoveFile {
                from: "main.go".into(),
                to: ".env".into(),
                expected_raw_hash: RAW_HASH.into(),
            },
            GraphEditLeg::MoveFile {
                from: ".env".into(),
                to: "public.go".into(),
                expected_raw_hash: RAW_HASH.into(),
            },
        ];
        if cfg!(unix) {
            legs.push(GraphEditLeg::DeleteFile {
                path: "vars.go".into(),
                expected_raw_hash: RAW_HASH.into(),
            });
        }
        for leg in legs {
            let described = format!("{leg:?}");
            let err = server
                .run_graph_edit(params(&artifact, leg))
                .await
                .expect_err("a .env leg must refuse");
            assert!(
                matches!(err, GddToolError::EnvPath { .. }),
                "{described}: expected EnvPath, got {err:?}"
            );
        }
        assert_eq!(
            std::fs::read_to_string(dir.path().join(".env")).unwrap(),
            "KEY=secret\n"
        );
        assert_eq!(
            std::fs::read_to_string(dir.path().join("main.go")).unwrap(),
            SRC
        );
        assert!(!dir.path().join("svc").exists(), "nothing created");
        assert!(!dir.path().join("prod.env").exists(), "nothing created");
        assert!(!dir.path().join(".env.local").exists(), "nothing created");
        assert!(!dir.path().join(".env.staging").exists(), "nothing moved");
        assert!(!dir.path().join("public.go").exists(), "nothing moved");
        assert!(scope_is_empty(&server, &scope).await, "no row staged");
        let tag = rmcp::ErrorData::from(GddToolError::EnvPath {
            path: ".env".into(),
        });
        assert_eq!(tag.code, rmcp::model::ErrorCode::INVALID_PARAMS);
        assert_eq!(
            tag.data.expect("machine tag")["hylla_error"],
            "env_path_refused"
        );

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: ".env.example".into(),
                    content: "KEY=\n".into(),
                },
            ))
            .await
            .expect("an env template is not barred");
        assert_eq!(
            std::fs::read_to_string(dir.path().join(".env.example")).unwrap(),
            "KEY=\n"
        );
    }

    /// Each graph leg's env-file guard, driven by a case only that guard can
    /// catch: removing any one of them lets its case through or fail as
    /// something other than [`GddToolError::EnvPath`].
    mod env_guards {
        use pretty_assertions::assert_eq;

        use super::*;

        fn expect_env(result: Result<impl std::fmt::Debug, GddToolError>, case: &str) {
            match result {
                Err(GddToolError::EnvPath { .. }) => {}
                other => panic!("{case}: expected EnvPath, got {other:?}"),
            }
        }

        fn add_node(dir: &tempfile::TempDir, segment: &str, name: &str) -> GraphEditAddNodeParams {
            GraphEditAddNodeParams {
                name: name.into(),
                ..cr_add_node(&repo(dir), artifact().artifact_id.as_str(), segment)
            }
        }

        fn update(
            dir: &tempfile::TempDir,
            id: &NodeId,
            name: Option<&str>,
        ) -> GraphEditUpdateMetadataParams {
            GraphEditUpdateMetadataParams {
                repo_path: repo(dir),
                corpus: false,
                artifact_id: Some(artifact().artifact_id.to_string()),
                branch: Some(artifact().branch.to_string()),
                node_id: id.to_string(),
                name: name.map(Into::into),
                content: Some("v2".into()),
            }
        }

        /// A committed node named `name`, located at `path` when one is given.
        async fn seed(
            server: &HyllaServer,
            segment: &str,
            name: &str,
            path: Option<&str>,
        ) -> NodeId {
            let artifact = artifact();
            let scope = Scope::Artifact(artifact.clone());
            let id = NodeIdBuilder::new(&artifact).segment(segment).build();
            let mut n = node(
                id.clone(),
                scope.clone(),
                path.unwrap_or("unused"),
                "doc.Note",
            );
            n.core.name = name.into();
            if path.is_none() {
                n.core.locator = None;
            }
            server
                .storage()
                .apply(ChangeSet {
                    position: fixture_position(),
                    scope,
                    evict_file_paths: Vec::new(),
                    nodes: vec![n],
                    edges: Vec::new(),
                })
                .await
                .expect("seed node");
            id
        }

        /// `add_node` checks the segment and the name apart: each case names a
        /// `*.env` in one of them only.
        #[tokio::test]
        async fn tools_gdd_add_node_refuses_an_env_segment_or_name() {
            let (server, dir) = mode2_server().await;
            let scope = Scope::Artifact(artifact());
            expect_env(
                server.run_add_node(add_node(&dir, ".env", "notes")).await,
                "segment .env",
            );
            expect_env(
                server
                    .run_add_node(add_node(&dir, "notes", "prod.env"))
                    .await,
                "name prod.env",
            );
            expect_env(
                server
                    .run_add_node(add_node(&dir, ".env.local", "notes"))
                    .await,
                "segment .env.local",
            );
            expect_env(
                server
                    .run_add_node(add_node(&dir, "notes", ".ENV.Production"))
                    .await,
                "name .ENV.Production",
            );
            assert!(scope_is_empty(&server, &scope).await, "no row minted");
        }

        /// `update_metadata` checks the new name, the target's own name and the
        /// target's file: each case puts a `*.env` in one of them only.
        #[tokio::test]
        async fn tools_gdd_update_metadata_refuses_an_env_name_target_or_file() {
            let (server, dir) = mode2_server().await;
            let plain = seed(&server, "notes", "notes", None).await;
            expect_env(
                server
                    .run_update_metadata(update(&dir, &plain, Some(".env")))
                    .await,
                "new name .env",
            );
            expect_env(
                server
                    .run_update_metadata(update(&dir, &plain, Some(".env.local")))
                    .await,
                "new name .env.local",
            );
            let named = seed(&server, "named", "app.ENV", None).await;
            expect_env(
                server.run_update_metadata(update(&dir, &named, None)).await,
                "target named app.ENV",
            );
            let file = dir.path().join("cfg").join("prod.env");
            let located = seed(&server, "located", "located", Some(file.to_str().unwrap())).await;
            expect_env(
                server
                    .run_update_metadata(update(&dir, &located, None))
                    .await,
                "target in prod.env",
            );
            let file = dir.path().join("cfg").join(".env.production");
            let dotted = seed(&server, "dotted", "dotted", Some(file.to_str().unwrap())).await;
            expect_env(
                server
                    .run_update_metadata(update(&dir, &dotted, None))
                    .await,
                "target in .env.production",
            );
            let scope = Scope::Artifact(artifact());
            for id in [&plain, &named, &located, &dotted] {
                let row = server.storage().get_node(&scope, id).await.expect("row");
                assert!(
                    row.version.version_start == Snapshot::new(1) && row.core.content.is_none(),
                    "{id} was advanced"
                );
            }
        }

        /// `edit_region` checks the locator's path as the graph holds it: here
        /// its directory is gone, so only that check can name the env file.
        #[tokio::test]
        async fn tools_gdd_edit_region_refuses_a_locator_naming_an_env_file() {
            for file in ["gone/.env", "gone/.env.local"] {
                let dir = tempfile::tempdir().unwrap();
                let artifact = artifact();
                let scope = Scope::Artifact(artifact.clone());
                let id = NodeIdBuilder::new(&artifact)
                    .segment(format!("{file}/KEY"))
                    .build();
                let server = server_with(
                    node(id.clone(), scope, file, "code.Function"),
                    Scope::Artifact(artifact.clone()),
                    ScopeBinding::unrestricted(),
                )
                .await;
                record_root(&server, &artifact, dir.path()).await;
                expect_env(
                    server
                        .run_graph_edit(params(
                            &artifact,
                            GraphEditLeg::EditRegion {
                                node_id: id.to_string(),
                                new_text: "KEY=leaked".into(),
                            },
                        ))
                        .await,
                    &format!("locator {file}"),
                );
            }
        }

        /// `edit_region` also checks where the locator resolves: a node whose
        /// file is a symlink to `.env` is refused, and the `.env` is untouched.
        /// The coordinator sees only the link's own name, so nothing else
        /// catches it.
        #[cfg(unix)]
        #[tokio::test]
        async fn tools_gdd_edit_region_refuses_a_file_that_resolves_to_an_env_file() {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join(".env"), SRC).unwrap();
            std::os::unix::fs::symlink(dir.path().join(".env"), dir.path().join("vars.go"))
                .unwrap();
            let artifact = artifact();
            let scope = Scope::Artifact(artifact.clone());
            let id = NodeIdBuilder::new(&artifact).segment("vars.go/a").build();
            let server = server_with(
                node(id.clone(), scope.clone(), "vars.go", "code.Function"),
                scope,
                ScopeBinding::unrestricted(),
            )
            .await;
            record_root(&server, &artifact, dir.path()).await;
            expect_env(
                server
                    .run_graph_edit(params(
                        &artifact,
                        GraphEditLeg::EditRegion {
                            node_id: id.to_string(),
                            new_text: "func a() { return }".into(),
                        },
                    ))
                    .await,
                "vars.go -> .env",
            );
            assert_eq!(
                std::fs::read_to_string(dir.path().join(".env")).unwrap(),
                SRC,
                "the .env is as found"
            );
        }

        /// `gdd_read` checks the locator's path as named and as it resolves:
        /// each case puts an env file in one of them only, so each check is
        /// the only one that can refuse it. Neither hands back the bytes.
        #[cfg(unix)]
        #[tokio::test]
        async fn tools_gdd_read_refuses_an_env_file_named_or_resolved() {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("real.go"), SRC).unwrap();
            std::os::unix::fs::symlink(dir.path().join("real.go"), dir.path().join(".env.local"))
                .unwrap();
            std::fs::write(dir.path().join(".env.production"), SRC).unwrap();
            std::os::unix::fs::symlink(
                dir.path().join(".env.production"),
                dir.path().join("vars.go"),
            )
            .unwrap();
            let artifact = artifact();
            let scope = Scope::Artifact(artifact.clone());
            for (file, case) in [
                (".env.local", "named .env.local"),
                ("vars.go", "vars.go -> .env.production"),
            ] {
                let path = dir.path().join(file);
                let id = NodeIdBuilder::new(&artifact)
                    .segment(format!("{file}/a"))
                    .build();
                let server = server_with(
                    node(
                        id.clone(),
                        scope.clone(),
                        path.to_str().unwrap(),
                        "code.Function",
                    ),
                    scope.clone(),
                    ScopeBinding::unrestricted(),
                )
                .await;
                expect_env(
                    server
                        .run_gdd_read(read_params(&artifact, &id.to_string()))
                        .await,
                    case,
                );
            }
        }

        /// `gdd_commit` checks every session path: a working row over a
        /// `*.env` that reached the band from outside GDD is never staged or
        /// promoted.
        #[tokio::test]
        async fn tools_gdd_commit_refuses_a_session_path_naming_an_env_file() {
            for name in ["prod.env", ".env.production"] {
                commit_refuses_a_session_path(name).await;
            }
        }

        async fn commit_refuses_a_session_path(name: &str) {
            let (server, dir, artifact, _id) = commit_fixture().await;
            let before = server.storage().snapshot_versions(&artifact).await.unwrap();
            let scope = Scope::Artifact(artifact.clone());
            let env = dir.path().join(name);
            std::fs::write(&env, "KEY=secret\n").unwrap();
            let env_id = NodeIdBuilder::new(&artifact).segment(name).build();
            let mut env_node = node(
                env_id.clone(),
                scope.clone(),
                env.to_str().unwrap(),
                "doc.Note",
            );
            env_node.version = SnapshotWindow::open(Snapshot::working(1, 1).unwrap());
            server
                .storage()
                .advance_working_set(vec![WorkingSetOp::Open(WorkingOpen {
                    node: env_node,
                    position: fixture_position(),
                })])
                .await
                .expect("a working row from outside GDD");

            expect_env(
                server
                    .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
                    .await,
                &format!("session path {name}"),
            );
            let row = server.storage().get_node(&scope, &env_id).await.unwrap();
            assert!(row.version.version_start.is_working(), "nothing promoted");
            assert_eq!(
                server.storage().snapshot_versions(&artifact).await.unwrap(),
                before,
                "the refusal records no new publication"
            );
        }
    }

    /// A lexically clean relative path that leaves the root through a symlink
    /// is refused, even though the symlink target is itself TRUSTED — the trust
    /// table cannot see this escape, only the root check can.
    #[tokio::test]
    async fn tools_gdd_file_legs_refuse_a_symlink_escape_from_the_root() {
        let root = tempfile::tempdir().unwrap();
        let outside = tempfile::tempdir().unwrap();
        std::fs::write(outside.path().join("victim.go"), SRC).unwrap();
        std::os::unix::fs::symlink(outside.path(), root.path().join("out")).unwrap();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        // temp_trust trusts the whole temp dir, so `outside` IS trusted.
        let server = empty_server(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, root.path()).await;

        let legs = [
            GraphEditLeg::CreateFile {
                path: "out/new.go".into(),
                content: SRC.into(),
            },
            GraphEditLeg::DeleteFile {
                path: "out/victim.go".into(),
                expected_raw_hash: RAW_HASH.into(),
            },
            GraphEditLeg::MoveFile {
                from: "out/victim.go".into(),
                to: "stolen.go".into(),
                expected_raw_hash: RAW_HASH.into(),
            },
        ];
        for leg in legs {
            let err = server
                .run_graph_edit(params(&artifact, leg))
                .await
                .expect_err("a symlink escape must refuse");
            assert!(
                matches!(err, GddToolError::PathEscapesArtifactRoot { .. }),
                "expected PathEscapesArtifactRoot, got {err:?}"
            );
        }
        assert!(!outside.path().join("new.go").exists(), "nothing created");
        assert_eq!(
            std::fs::read_to_string(outside.path().join("victim.go")).unwrap(),
            SRC,
            "nothing deleted or moved"
        );
        assert!(!root.path().join("stolen.go").exists());
        assert!(scope_is_empty(&server, &scope).await, "no row staged");
    }

    /// A file leg with no recorded checkout refuses by name rather than
    /// resolving the relative path against this process's cwd.
    #[tokio::test]
    async fn tools_gdd_file_leg_without_a_recorded_root_refuses() {
        let artifact = artifact();
        let server = empty_server(ScopeBinding::unrestricted()).await;
        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: "Cargo.toml".into(),
                    content: "x".into(),
                },
            ))
            .await
            .expect_err("no artifact_roots row must refuse");
        assert!(
            matches!(err, GddToolError::ArtifactRootUnknown { .. }),
            "expected ArtifactRootUnknown, got {err:?}"
        );
    }

    /// THE LOOP: read a region through MCP, derive the replacement FROM what was
    /// read, edit with it, and read again to see the landed bytes — the whole
    /// cycle with no builtin file tool anywhere in it.
    #[tokio::test]
    async fn tools_gdd_read_region_drives_an_edit_and_sees_it_land() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;

        let read = server
            .run_gdd_read(read_params(&artifact, &id.to_string()))
            .await
            .expect("region read");
        assert_eq!(read.text, "func a() {}");
        assert_eq!(read.start_byte, Some(START_BYTE));
        assert_eq!(read.end_byte, Some(END_BYTE));
        assert_eq!(read.region_hash.as_deref(), Some(REGION_HASH));

        // The edit is built FROM the read — a read that cannot drive an edit
        // has not closed anything.
        let new_text = read.text.replace("{}", "{ return }");
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: new_text.clone(),
                },
            ))
            .await
            .expect("edit driven by the read");

        let after = server
            .run_gdd_read(read_params(&artifact, &id.to_string()))
            .await
            .expect("post-edit read");
        assert_eq!(after.text, new_text, "the read sees the landed edit");
        assert_ne!(after.region_hash, read.region_hash);
    }

    /// A whole-file `file.Source` node carries NO locator (ingest parks the source
    /// in `content`), so the whole-file read must serve that shape.
    #[tokio::test]
    async fn tools_gdd_read_whole_file_for_a_locator_less_code_file_node() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go").build();
        let mut n = node(id.clone(), scope.clone(), "unused", "file.Source");
        n.core.locator = None;
        n.core.content = Some(SRC.to_string());
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;

        let read = server
            .run_gdd_read(read_params(&artifact, &id.to_string()))
            .await
            .expect("whole-file read");
        assert_eq!(read.text, SRC);
        assert_eq!(read.kind, "file.Source");
        assert_eq!(read.path, None);
        assert_eq!(read.start_byte, None);
        assert_eq!(read.region_hash, None);
    }

    /// The read honours the write legs' trust gate: an untrusted repo is refused
    /// before any disk touch, exactly as an edit of the same node would be.
    #[tokio::test]
    async fn tools_gdd_read_refuses_an_untrusted_repo() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted())
            .await
            .with_trust(empty_trust().await);

        let err = server
            .run_gdd_read(read_params(&artifact, &id.to_string()))
            .await
            .expect_err("untrusted read must refuse");
        assert!(
            matches!(
                err,
                GddToolError::Scope(McpError::UntrustedRepo {
                    reason: Untrusted::Asked,
                    ..
                })
            ),
            "{err:?}"
        );
    }

    /// An untrusted leg leaves the owner a request for the artifact's
    /// checkout — the whole tree, not the one file — and a decision made
    /// anywhere takes it off the pending list.
    #[tokio::test]
    async fn an_untrusted_leg_asks_the_owner_about_the_artifact_checkout() {
        let dir = tempfile::tempdir().unwrap();
        let root = Utf8PathBuf::from_path_buf(std::fs::canonicalize(dir.path()).unwrap()).unwrap();
        let path = root.join("main.go");
        std::fs::write(&path, SRC).unwrap();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), path.as_str(), "code.Function");
        let db = SettingsDb::open_in_memory().await.expect("settings db");
        db.artifact_root_set(
            artifact.artifact_id.as_str(),
            artifact.branch.as_str(),
            &root,
        )
        .await
        .expect("record the checkout");
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted())
            .await
            .with_trust(TrustGate::new(db.clone()));

        assert!(db.trust_requests_pending().await.unwrap().is_empty());
        server
            .run_gdd_read(read_params(&artifact, &id.to_string()))
            .await
            .expect_err("untrusted read must refuse");
        let pending: Vec<_> = db
            .trust_requests_pending()
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.path)
            .collect();
        assert_eq!(pending, vec![root.clone()]);

        db.trust_set(&root, TrustKind::Repo, TrustDecision::Trusted)
            .await
            .unwrap();
        assert!(db.trust_requests_pending().await.unwrap().is_empty());
    }

    /// With no recorded checkout the request names the refused path itself.
    #[tokio::test]
    async fn an_untrusted_leg_outside_any_checkout_asks_about_the_path() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let canonical = Utf8PathBuf::from_path_buf(std::fs::canonicalize(&path).unwrap()).unwrap();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(
            id.clone(),
            scope.clone(),
            path.to_str().unwrap(),
            "code.Function",
        );
        let db = SettingsDb::open_in_memory().await.expect("settings db");
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted())
            .await
            .with_trust(TrustGate::new(db.clone()));

        server
            .run_gdd_read(read_params(&artifact, &id.to_string()))
            .await
            .expect_err("untrusted read must refuse");
        let pending: Vec<_> = db
            .trust_requests_pending()
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.path)
            .collect();
        assert_eq!(pending, vec![canonical]);
    }

    /// DL-79 head-band unify (fork A) at the MCP LAYER: after `promote_working`
    /// advances committed HEAD to `committed(N+1)`, the NEXT GDD leg's
    /// `next_working` band PREDICTION (reads `artifacts.latest_version`) and
    /// storage's `advance_working` session-band ENFORCEMENT (reads the derived
    /// `artifact_head_committed_band`) MUST agree. Pre-fix promote moved only the
    /// derived head, leaving the column at band `N`, so the post-promote create
    /// below predicted `working(N, 1)` while storage enforced `N+1` →
    /// `SessionBandMismatch` BRICK. Storage-only green is insufficient — the brick
    /// surfaces through `next_working`, so this locks the fix at the MCP boundary.
    #[tokio::test]
    async fn tools_gdd_next_working_after_promote_mints_next_band_no_session_mismatch() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        // Committed (band-0) seed; the first edit closes+mints working(1, 1).
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;

        // Session 1: first edit → working(1, 1).
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            ))
            .await
            .expect("first edit");

        // Commit band 1 → committed(2). DL-79: promote advances the artifacts
        // `latest_version` column (MCP next_working's band source) to committed(2)
        // IN-TXN, unifying it with the derived head promote already moves.
        let report = server
            .storage()
            .promote_working(hylla_storage::PromoteWorking {
                position: publication_params().resolve().unwrap(),
                artifact: artifact.clone(),
                band: 1,
                version: None,
                label: None,
                git_hash: None,
                source_git_hash: None,
            })
            .await
            .expect("promote band 1");
        assert_eq!(report.committed_snapshot, Snapshot::committed(2).unwrap());

        // Session 2: create a NEW file. next_working reads the column (now band 2)
        // and predicts working(2, 1); storage enforces the derived head band 2 —
        // they MATCH, so the create lands with NO SessionBandMismatch (pre-fix:
        // column band 1 → predicted working(1, 1) → typed SessionBandMismatch).
        record_root(&server, &artifact, dir.path()).await;
        let new_path_str = "new.go".to_string();
        let out = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: new_path_str.clone(),
                    content: SRC.to_string(),
                },
            ))
            .await
            .expect("post-promote create must not brick on SessionBandMismatch");

        let new_id = NodeIdBuilder::new(&artifact)
            .segment(new_path_str.as_str())
            .build();
        assert_eq!(out.node_id, new_id.to_string());
        let minted = server
            .storage()
            .get_node(&scope, &new_id)
            .await
            .expect("minted node");
        assert_eq!(
            minted.version.version_start,
            Snapshot::working(2, 1).unwrap(),
            "post-promote create mints the CURRENT band working(2, 1), never the retired band 1"
        );
    }

    // ---- D5b `hylla_gdd_commit` ------------------------------------------

    /// The explicit git signature `hylla_gdd_commit` stamps every commit with —
    /// NEVER a gitconfig read.
    fn commit_identity() -> crate::CommitIdentity {
        crate::CommitIdentity {
            name: "Hylla Test".into(),
            email: "test@hylla.io".into(),
        }
    }

    #[test]
    fn commit_requires_resolved_publication_coordinates_on_the_wire() {
        let mut wire = serde_json::json!({
            "repo_path": "/fixture", "artifact_id": "fixture", "branch": "main",
            "message": "publish", "allow_dirty": false,
        });
        assert!(serde_json::from_value::<GddCommitParams>(wire.clone()).is_err());
        wire["publication_position"] = serde_json::json!({
            "release_value": 1_i64 << 42, "release_scheme": "semver_bitpack",
            "draft": false, "git_ordinal": 23, "ingest_count": 38,
        });
        let accepted = serde_json::from_value::<GddCommitParams>(wire.clone()).unwrap();
        let position = accepted.publication_position.resolve().unwrap();
        assert_eq!(position.git, Some(23));
        assert_eq!(position.snapshot.value(), 38);
        wire["publication_position"]["ingest_count"] = (-1).into();
        let malformed = serde_json::from_value::<GddCommitParams>(wire).unwrap();
        assert!(malformed.publication_position.resolve().is_err());
    }

    fn publication_params() -> GddPublicationPosition {
        let mut position = fixture_position();
        position.release.value += 1;
        position.release.draft = true;
        GddPublicationPosition {
            release_value: position.release.value,
            release_scheme: GddReleaseScheme::SemverBitpack,
            draft: position.release.draft,
            git_ordinal: position.git,
            ingest_count: position.snapshot.value(),
        }
    }

    fn git_tip(path: &str) -> Option<(String, i64)> {
        let tip = hylla_ingest::git::head_provenance(camino::Utf8Path::new(path)).ok()?;
        Some((tip.hash, tip.ordinal))
    }

    async fn fixture_head_unchanged(
        server: &HyllaServer,
        artifact: &ArtifactRef,
        path: &str,
    ) -> bool {
        let hylla_storage::IngestProducerState::Published(provenance) = server
            .storage()
            .ingest_producer_state(artifact)
            .await
            .unwrap()
        else {
            panic!("fixture base must be published")
        };
        match provenance.git {
            hylla_storage::IngestGit::Tip { hash, ordinal } => {
                git_tip(path) == Some((hash, ordinal))
            }
            hylla_storage::IngestGit::Gitless => git_tip(path).is_none(),
        }
    }

    fn commit_params(artifact: &ArtifactRef, repo_path: &str) -> GddCommitParams {
        let mut publication_position = publication_params();
        publication_position.git_ordinal = git_tip(repo_path).map(|(_, ordinal)| ordinal + 1);
        GddCommitParams {
            publication_position,
            repo_path: repo_path.to_string(),
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            message: "gdd commit".into(),
            allow_dirty: false,
        }
    }

    /// Inits a real git worktree with HEAD DETERMINISTICALLY on `refs/heads/main`
    /// — independent of the host's `init.defaultBranch` git config (which
    /// `gix::init` honours), so the D5b branch guard's happy path never depends on
    /// dev-machine config. Writing the HEAD symref directly is the exact on-disk
    /// format git itself uses for an unborn branch.
    fn init_git_repo_on_main(path: &std::path::Path) {
        gix::init(path).expect("git init");
        std::fs::write(path.join(".git/HEAD"), "ref: refs/heads/main\n")
            .expect("pin unborn HEAD to refs/heads/main");
    }

    /// Commit only the declared fixture files, with the explicit test identity.
    fn born_fixture_git(path: &std::path::Path, files: &[&str]) -> hylla_storage::IngestGit {
        let repository = gix::open(path).unwrap();
        let mut tree = repository
            .edit_tree(repository.head_tree_id_or_empty().unwrap().detach())
            .unwrap();
        for file in files {
            tree.upsert(
                *file,
                gix::object::tree::EntryKind::Blob,
                repository
                    .write_blob(std::fs::read(path.join(file)).unwrap())
                    .unwrap()
                    .detach(),
            )
            .unwrap();
        }
        let tree = tree.write().unwrap().detach();
        let sig = gix::actor::SignatureRef {
            name: "Hylla Test".into(),
            email: "test@hylla.io".into(),
            time: "0 +0000",
        };
        repository
            .commit_as(
                sig,
                sig,
                "refs/heads/main",
                "fixture base",
                tree,
                Vec::<gix::ObjectId>::new(),
            )
            .unwrap();
        repository
            .index_from_tree(&tree)
            .unwrap()
            .write(gix::index::write::Options::default())
            .unwrap();
        let (hash, ordinal) = git_tip(path.to_str().unwrap()).unwrap();
        hylla_storage::IngestGit::Tip { hash, ordinal }
    }

    /// Seeds a real born git worktree on `main` with `main.go` on
    /// disk + a committed (band-0) graph node, plus a first `edit_region` so ONE
    /// open working-band row exists — the standard D5b commit fixture. Returns
    /// the server (trust + commit identity wired), tempdir, artifact, node id.
    async fn commit_fixture() -> (HyllaServer, tempfile::TempDir, ArtifactRef, NodeId) {
        let dir = tempfile::tempdir().unwrap();
        init_git_repo_on_main(dir.path());
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        let git = born_fixture_git(dir.path(), &["main.go"]);
        let server = server_with_base(n, scope, ScopeBinding::unrestricted(), git)
            .await
            .with_commit_identity(commit_identity());
        record_root(&server, &artifact, dir.path()).await;

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            ))
            .await
            .expect("session-1 edit → working(1, 1)");
        (server, dir, artifact, id)
    }

    /// HAPPY PATH: edit → commit records the hash → the band promotes to
    /// committed(2), the write-once mapping carries the commit hash, the git
    /// commit is stamped with OUR explicit signature (never gitconfig), and a
    /// second session commit advances head to committed(3) (N+2 across two
    /// commits). Also locks the [`hylla_storage::PromoteReport`] passthrough.
    #[tokio::test]
    async fn tools_gdd_commit_records_hash_promotes_band_and_second_session_advances() {
        let (server, dir, artifact, id) = commit_fixture().await;
        let scope = Scope::Artifact(artifact.clone());

        let out = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("session-1 commit");
        // PromoteReport passthrough (verbatim, NO SILENT CAPS).
        assert_eq!(
            out.ordinal, 2,
            "working band 1 promotes to committed band 2"
        );
        assert_eq!(
            out.committed_snapshot,
            Snapshot::committed(2).unwrap().value()
        );
        assert!(out.rows_promoted >= 1, "the edited node re-stamped forward");
        assert!(out.other_working_bands.is_empty(), "single-session promote");
        assert!(
            out.commit.as_deref().is_some_and(|h| !h.is_empty()),
            "a real commit hash"
        );

        // hash recorded in the write-once snapshot_versions mapping at committed(2).
        let maps = server.storage().snapshot_versions(&artifact).await.unwrap();
        let m = maps
            .iter()
            .find(|m| m.snapshot == Snapshot::committed(2).unwrap())
            .expect("mapping recorded at committed(2)");
        assert_eq!(
            m.git_hash.as_deref(),
            out.commit.as_deref(),
            "the promote recorded the git commit hash"
        );

        // git HEAD carries OUR explicit signature — proof commit_as, not commit().
        let grepo = gix::open(dir.path()).unwrap();
        let head = grepo.head_commit().unwrap();
        assert_eq!(Some(head.id().to_string()), out.commit);
        let author = head.author().unwrap();
        assert_eq!(author.name.to_string(), "Hylla Test");
        assert_eq!(author.email.to_string(), "test@hylla.io");

        // Session 2: edit again → working(2, 1); commit → committed(3).
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return 42 }".into(),
                },
            ))
            .await
            .expect("session-2 edit");
        let out2 = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("session-2 commit");
        assert_eq!(
            out2.ordinal, 3,
            "second session advances head to committed(3)"
        );
        assert_ne!(
            out2.commit, out.commit,
            "a fresh commit (parent = commit-1)"
        );

        // A third session's edit mints in band 3 — head advanced N+2 over 2 commits.
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return 7 }".into(),
                },
            ))
            .await
            .expect("session-3 edit");
        let node3 = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            node3.version.version_start.band(),
            3,
            "post-2-commits edit mints in the current committed band 3"
        );
    }

    fn abandon_params(artifact: &ArtifactRef, repo_path: &str) -> GddAbandonParams {
        GddAbandonParams {
            repo_path: repo_path.to_string(),
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            force: false,
        }
    }

    /// A BOUND `ScopeBinding` pinning `artifact` + a fixed GDD `session_id` — the
    /// lagom-minted authority shape a spawned agent carries (its writes land only
    /// in this session's band; it cannot forge another identity, §6.7.6.2).
    fn bound_binding(artifact: &ArtifactRef, session_id: &str) -> ScopeBinding {
        use crate::authority::{AuthorityBinding, ShadowSessionIdentity, VersionPin};
        ScopeBinding::unrestricted().with_authority(Some(AuthorityBinding {
            artifact: artifact.clone(),
            version_pin: VersionPin::Latest,
            version_range: None,
            identity: Some(ShadowSessionIdentity {
                session_id: Some(session_id.to_string()),
                shadow_id: None,
            }),
        }))
    }

    /// D7/D8 ACCEPTANCE: a session (file edit + a session-CREATED file) →
    /// `hylla_gdd_abandon` restores the worktree to committed HEAD (edited file
    /// reverts, created file deleted), wipes the working band, leaves HEAD
    /// unmoved, and a SECOND abandon is idempotently clean.
    #[tokio::test]
    async fn tools_gdd_abandon_restores_worktree_wipes_band_and_is_idempotent() {
        let (server, dir, artifact, id) = commit_fixture().await;
        let scope = Scope::Artifact(artifact.clone());

        // Commit session 1 so HEAD carries main.go — the pre-session committed state.
        server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("session-1 commit establishes HEAD");
        let head_before = gix::open(dir.path())
            .unwrap()
            .head_commit()
            .unwrap()
            .id()
            .to_string();
        let main_path = dir.path().join("main.go");
        let committed_bytes = std::fs::read(&main_path).unwrap();

        // Session 2: edit main.go (disk diverges + a working row opens) AND create
        // a brand-new file (a session-CREATED, git-untracked path).
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return 999 }".into(),
                },
            ))
            .await
            .expect("session-2 edit → working(2, 1)");
        assert_ne!(
            std::fs::read(&main_path).unwrap(),
            committed_bytes,
            "the edit diverged main.go from committed HEAD"
        );
        let newf = dir.path().join("newfile.go");
        create(&server, &artifact, "newfile.go", "package x\n").await;
        assert!(newf.exists(), "the session created newfile.go on disk");

        // Abandon.
        let out = server
            .run_gdd_abandon(abandon_params(&artifact, &repo(&dir)))
            .await
            .expect("abandon");

        // FILE side: edited file reverted to committed HEAD bytes, created file gone.
        assert_eq!(
            std::fs::read(&main_path).unwrap(),
            committed_bytes,
            "main.go restored to committed HEAD bytes"
        );
        assert!(
            !newf.exists(),
            "session-created newfile.go deleted on abandon"
        );
        assert!(
            out.restored_paths.iter().any(|p| p == "main.go")
                && out.restored_paths.iter().any(|p| p == "newfile.go"),
            "both session paths reported restored: {:?}",
            out.restored_paths
        );

        // GRAPH side: working band wiped — the node reads at committed HEAD again.
        assert!(out.nodes_removed >= 1, "working rows were removed");
        let n = server.storage().get_node(&scope, &id).await.unwrap();
        assert!(
            !n.version.version_start.is_working(),
            "main.go node reopened at committed HEAD (band un-working)"
        );

        // HEAD never moved (abandon never commits).
        assert_eq!(
            head_before,
            gix::open(dir.path())
                .unwrap()
                .head_commit()
                .unwrap()
                .id()
                .to_string(),
            "abandon leaves committed HEAD identical"
        );

        // IDEMPOTENT: a second abandon finds no working rows / no session paths.
        let again = server
            .run_gdd_abandon(abandon_params(&artifact, &repo(&dir)))
            .await
            .expect("second abandon is clean");
        assert_eq!(again.nodes_removed, 0, "no working rows left to remove");
        assert!(
            again.restored_paths.is_empty(),
            "no session paths remain: {:?}",
            again.restored_paths
        );
    }

    /// D7/D8 ANTI-CLOBBER: a path externally overwritten AFTER the GDD edit is a
    /// LOUD `Drift` reject that touches NOTHING (band intact) — `force:true` then
    /// restores it to committed HEAD anyway (the explicit "discard my external
    /// edit too" escape).
    #[tokio::test]
    async fn tools_gdd_abandon_refuses_drifted_path_unless_forced() {
        let (server, dir, artifact, id) = commit_fixture().await;
        let scope = Scope::Artifact(artifact.clone());
        server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("commit establishes HEAD");
        let main_path = dir.path().join("main.go");
        let committed_bytes = std::fs::read(&main_path).unwrap();

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return 1 }".into(),
                },
            ))
            .await
            .expect("session-2 edit");
        // External writer diverges the session file from its working-row hash.
        std::fs::write(&main_path, "func a() { EXTERNAL }\n").unwrap();

        let err = server
            .run_gdd_abandon(abandon_params(&artifact, &repo(&dir)))
            .await
            .unwrap_err();
        assert!(
            matches!(err, GddToolError::Drift { .. }),
            "external drift is a loud refuse, got {err}"
        );
        // Band untouched: the working row is still open (nothing was abandoned).
        let n = server.storage().get_node(&scope, &id).await.unwrap();
        assert!(
            n.version.version_start.is_working(),
            "drift refuse wiped nothing"
        );

        // force:true restores to committed HEAD regardless of the external edit.
        let out = server
            .run_gdd_abandon(GddAbandonParams {
                force: true,
                ..abandon_params(&artifact, &repo(&dir))
            })
            .await
            .expect("forced abandon");
        assert_eq!(
            std::fs::read(&main_path).unwrap(),
            committed_bytes,
            "force restored committed HEAD bytes over the external edit"
        );
        assert!(out.nodes_removed >= 1, "forced abandon wiped the band");
    }

    /// U4 finding 3 CRASH-RESUME: a prior abandon that crashed AFTER restoring the
    /// worktree to HEAD but BEFORE wiping the band leaves live bytes == HEAD with
    /// the working rows still alive. The retry (NO `force`) must RESUME — the
    /// HEAD-aware gate ACCEPTS the already-restored bytes instead of drift-rejecting
    /// them (the old byte-hash-only gate saw `live == HEAD != working_hash` → Drift,
    /// making the docstring's "RESUMABLE" claim false).
    #[tokio::test]
    async fn tools_gdd_abandon_resumes_after_a_crash_between_restore_and_band_wipe() {
        let (server, dir, artifact, id) = commit_fixture().await;
        let scope = Scope::Artifact(artifact.clone());
        server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("commit establishes HEAD");
        let main_path = dir.path().join("main.go");
        let committed_bytes = std::fs::read(&main_path).unwrap();

        // Session 2: edit main.go (working row) + create a session file.
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return 5 }".into(),
                },
            ))
            .await
            .expect("session-2 edit diverges main.go");
        let newf = dir.path().join("newfile.go");
        create(&server, &artifact, "newfile.go", "package x\n").await;

        // Simulate the crash window: `git_restore_session` ALREADY ran (files back
        // to HEAD) but `abandon_working_band` did NOT (rows still open).
        std::fs::write(&main_path, &committed_bytes).unwrap();
        std::fs::remove_file(&newf).unwrap();

        // The retry (no force) RESUMES rather than drift-rejecting the restored bytes.
        let out = server
            .run_gdd_abandon(abandon_params(&artifact, &repo(&dir)))
            .await
            .expect("crash-window retry resumes without force (U4 finding 3)");
        assert!(
            out.nodes_removed >= 1,
            "the retry wiped the still-alive band"
        );
        let n = server.storage().get_node(&scope, &id).await.unwrap();
        assert!(
            !n.version.version_start.is_working(),
            "band reopened at committed HEAD on the resumed abandon"
        );
    }

    /// U4 finding 4 REMOVE ANTI-CLOBBER: a session-DELETED path that an external
    /// writer RECREATES with non-HEAD bytes must NOT be silently overwritten by the
    /// HEAD restore — the abandon (no `force`) fail-loud `Drift` refuses it, band
    /// intact; `force` then restores committed HEAD regardless.
    #[tokio::test]
    async fn tools_gdd_abandon_refuses_external_recreate_of_a_session_removed_path() {
        let (server, dir, artifact) = commit_repo_server().await;
        let del_path = "del.go".to_string();
        let del_disk = dir.path().join("del.go");

        // Commit del.go into HEAD ("package main\n").
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: del_path.clone(),
                    content: "package main\n".into(),
                },
            ))
            .await
            .expect("create del.go");
        server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("commit the create");

        // Session 2: delete del.go through GDD (drift-gated on its real raw hash) —
        // this yields a `SessionPath::Remove` in the abandon set.
        let del_id = NodeIdBuilder::new(&artifact)
            .segment(del_path.as_str())
            .build();
        let raw = server
            .storage()
            .get_node(&Scope::Artifact(artifact.clone()), &del_id)
            .await
            .unwrap()
            .core
            .locator
            .unwrap()
            .file_raw_hash
            .as_str()
            .to_string();
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: del_path.clone(),
                    expected_raw_hash: raw,
                },
            ))
            .await
            .expect("delete del.go");

        // External writer RECREATES the deleted path with DIFFERENT bytes.
        std::fs::write(&del_disk, "package EXTERNAL\n").unwrap();

        // No force → the recreate is a loud Drift refuse (a HEAD restore would
        // clobber it), touching nothing.
        let err = server
            .run_gdd_abandon(abandon_params(&artifact, &repo(&dir)))
            .await
            .unwrap_err();
        assert!(
            matches!(err, GddToolError::Drift { .. }),
            "external recreate of a removed path is a loud refuse, got {err}"
        );
        assert_eq!(
            std::fs::read_to_string(&del_disk).unwrap(),
            "package EXTERNAL\n",
            "the refuse left the external file untouched (no silent clobber)"
        );

        // force → restore committed HEAD over the external recreate.
        server
            .run_gdd_abandon(GddAbandonParams {
                force: true,
                ..abandon_params(&artifact, &repo(&dir))
            })
            .await
            .expect("forced abandon");
        assert_eq!(
            std::fs::read_to_string(&del_disk).unwrap(),
            "package main\n",
            "force restored committed HEAD bytes over the external recreate"
        );
    }

    #[tokio::test]
    async fn session_exact_base_survives_unbound_continuation_and_adoption() {
        let gate = temp_trust().await;
        let artifact = artifact();
        let identity = ShadowSessionIdentity {
            session_id: None,
            shadow_id: None,
        };
        // Raw snapshot 7 is deliberately not committed(band).
        let base = Snapshot::new(7);
        let first = gate
            .session_bind_or_check(&artifact, 1, &identity, base)
            .await
            .unwrap();
        assert!(
            matches!(first, hylla_settings::SessionBind::Bound { base: stored, .. } if stored == base)
        );
        let before = gate.session_get(&artifact, 1).await.unwrap().unwrap();
        assert_eq!(
            gate.session_bind_or_check(&artifact, 1, &identity, Snapshot::new(8))
                .await
                .unwrap(),
            hylla_settings::SessionBind::BaseConflict { base }
        );
        assert_eq!(
            gate.session_get(&artifact, 1).await.unwrap(),
            Some(before.clone())
        );
        let matched = gate
            .session_bind_or_check(&artifact, 1, &identity, base)
            .await
            .unwrap();
        let hylla_settings::SessionBind::Matched {
            generation,
            base: stored,
        } = matched
        else {
            panic!("same unbound owner must match");
        };
        assert_eq!(stored, base);
        let rival = ShadowSessionIdentity {
            session_id: Some("rival".into()),
            shadow_id: None,
        };
        assert!(matches!(
            gate.session_bind_or_check(&artifact, 1, &rival, base)
                .await
                .unwrap(),
            hylla_settings::SessionBind::Conflict { .. }
        ));
        assert_eq!(
            gate.session_get(&artifact, 1)
                .await
                .unwrap()
                .unwrap()
                .generation,
            generation
        );
        assert_eq!(
            gate.session_adopt(&artifact, 1, before.generation, &identity)
                .await
                .unwrap(),
            hylla_settings::SessionAdopt::Stale
        );
        assert!(
            matches!(gate.session_adopt(&artifact, 1, generation, &identity).await.unwrap(),
            hylla_settings::SessionAdopt::Adopted { base: stored, .. } if stored == base)
        );
        assert_eq!(
            gate.session_get(&artifact, 1).await.unwrap().unwrap().base,
            Some(base)
        );
        assert!(
            !gate
                .session_clear_generation(&artifact, 1, generation)
                .await
                .unwrap()
        );
    }

    #[tokio::test]
    async fn tools_gdd_create_uses_exact_published_base_axes() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let artifact = artifact();
        let candidate = publish_fixture_base(&storage, &artifact).await;
        let position = fixture_position();
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(temp_trust().await);
        let dir = tempfile::tempdir().unwrap();
        record_root(&server, &artifact, dir.path()).await;
        let output = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: "new.go".into(),
                    content: "package main\n".into(),
                },
            ))
            .await
            .unwrap();
        let id = super::super::search::parse_node_id(output.node_id);
        let row = server
            .storage()
            .get_node(&Scope::Artifact(artifact.clone()), &id)
            .await
            .unwrap();
        assert_eq!(row.axes, AxisWindows::open(position).unwrap());
        let owner = server
            .trust()
            .unwrap()
            .session_get(&artifact, 1)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(owner.base, Some(candidate));
        let before = owner.generation;
        let resumed = server
            .run_gdd_resume(GddResumeParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
            })
            .await
            .unwrap();
        assert!(!resumed.registry_cleared);
        let owner = server
            .trust()
            .unwrap()
            .session_get(&artifact, 1)
            .await
            .unwrap()
            .unwrap();
        assert_eq!(owner.base, Some(candidate));
        assert_ne!(owner.generation, before);
    }

    #[tokio::test]
    async fn tools_gdd_missing_exact_base_refuses_before_create_file() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(temp_trust().await);
        let dir = tempfile::tempdir().unwrap();
        let artifact = artifact();
        record_root(&server, &artifact, dir.path()).await;
        let target = dir.path().join("new.go");
        let error = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: "new.go".into(),
                    content: "package main\n".into(),
                },
            ))
            .await
            .unwrap_err();
        assert!(matches!(error, GddToolError::MissingSessionBase), "{error}");
        assert!(error.to_string().contains("next full ingest or commit"));
        assert!(!target.exists());
        assert!(
            server
                .storage()
                .working_band_state(&artifact)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            server
                .trust()
                .unwrap()
                .session_get(&artifact, 1)
                .await
                .unwrap()
                .is_none()
        );

        // An artifact row alone is not an exact-head publication record.
        server
            .storage()
            .upsert_artifact(
                &artifact,
                &hylla_storage::ArtifactMeta {
                    display_name: "legacy".into(),
                    latest_version: Snapshot::new(7),
                    split_label: None,
                    structural_only: false,
                },
            )
            .await
            .unwrap();
        let error = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: "new.go".into(),
                    content: "package main\n".into(),
                },
            ))
            .await
            .unwrap_err();
        assert!(matches!(error, GddToolError::MissingSessionBase), "{error}");
        assert!(!target.exists());
        assert!(
            server
                .storage()
                .working_band_state(&artifact)
                .await
                .unwrap()
                .is_none()
        );
        assert!(
            server
                .trust()
                .unwrap()
                .session_get(&artifact, 1)
                .await
                .unwrap()
                .is_none()
        );
    }

    /// U4 finding 5 BAND-POISONING RELEASE ([`SessionPinGuard`]): a FAILED first
    /// write releases its just-bound S2 pin (`settle(false)`), so the next rival
    /// binds cleanly — while a LANDED first write RETAINS it (`settle(true)`), so a
    /// rival still CONFLICTS. Locks the release-on-failure symmetry deterministically.
    #[tokio::test]
    async fn session_pin_guard_releases_on_failure_and_retains_on_landed_write() {
        use crate::authority::ShadowSessionIdentity;
        let gate = temp_trust().await;
        let artifact = artifact();
        let ident = ShadowSessionIdentity {
            session_id: Some("sess-a".into()),
            shadow_id: None,
        };
        let rival = ShadowSessionIdentity {
            session_id: Some("sess-b".into()),
            shadow_id: None,
        };

        // Band 1: bind then settle as a FAILED first write → pin CLEARED.
        let hylla_settings::SessionBind::Bound { generation: g1, .. } = gate
            .session_bind_or_check(&artifact, 1, &ident, Snapshot::new(1))
            .await
            .unwrap()
        else {
            panic!("first write must BIND");
        };
        SessionPinGuard::bound(gate.clone(), artifact.clone(), 1, g1)
            .settle(false)
            .await;
        assert!(
            matches!(
                gate.session_bind_or_check(&artifact, 1, &rival, Snapshot::new(1))
                    .await
                    .unwrap(),
                hylla_settings::SessionBind::Bound { .. }
            ),
            "a refused first write released the pin — the rival binds cleanly (no poisoning)"
        );

        // Band 2: bind then settle as a LANDED first write → pin RETAINED.
        let hylla_settings::SessionBind::Bound { generation: g2, .. } = gate
            .session_bind_or_check(&artifact, 2, &ident, Snapshot::new(2))
            .await
            .unwrap()
        else {
            panic!("first write must BIND");
        };
        SessionPinGuard::bound(gate.clone(), artifact.clone(), 2, g2)
            .settle(true)
            .await;
        assert!(
            matches!(
                gate.session_bind_or_check(&artifact, 2, &rival, Snapshot::new(2))
                    .await
                    .unwrap(),
                hylla_settings::SessionBind::Conflict { .. }
            ),
            "a landed first write retained the pin — the rival is refused"
        );

        // Inert guard (a Matched continuation) NEVER clears, even on failure.
        SessionPinGuard::inert().settle(false).await;
        assert!(
            matches!(
                gate.session_bind_or_check(&artifact, 2, &rival, Snapshot::new(2))
                    .await
                    .unwrap(),
                hylla_settings::SessionBind::Conflict { .. }
            ),
            "an inert guard left the existing pin intact"
        );
    }

    /// U4 finding 7 ACCEPTANCE gaps: a BOUND mode-2-only session (add_node, NO file)
    /// → `hylla_gdd_abandon` wipes the working graph row AND clears the session
    /// registry pin (`registry_cleared == true`) — the registry path exercised
    /// THROUGH abandon (prior abandon tests ran UNBOUND, skipping the registry).
    #[tokio::test]
    async fn tools_gdd_abandon_mode2_bound_session_wipes_band_and_clears_pin() {
        let dir = tempfile::tempdir().unwrap();
        init_git_repo_on_main(dir.path());
        let root = Utf8PathBuf::from_path_buf(std::fs::canonicalize(dir.path()).unwrap()).unwrap();
        let db = SettingsDb::open_in_memory().await.unwrap();
        db.trust_set(&root, TrustKind::Dir, TrustDecision::Trusted)
            .await
            .unwrap();
        seed_fixture_lsps(&db).await;
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        let artifact = ArtifactRef::new("github.com/me/A", "main").unwrap();
        publish_fixture_base(&storage, &artifact).await;
        let server = HyllaServer::new(bound_binding(&artifact, "sess-a"), Arc::new(storage))
            .with_trust(TrustGate::new(db.clone()));

        // Mode-2 add_node: binds the band (registry pin) + opens a file-less row.
        server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: dir.path().to_str().unwrap().to_string(),
                corpus: false,
                artifact_id: Some("github.com/me/A".into()),
                branch: Some("main".into()),
                segment: "meta/a".into(),
                kind: "doc.Note".into(),
                name: "n".into(),
                content: None,
            })
            .await
            .expect("mode-2 add_node binds the band");

        let out = server
            .run_gdd_abandon(GddAbandonParams {
                repo_path: dir.path().to_str().unwrap().to_string(),
                artifact_id: "github.com/me/A".into(),
                branch: "main".into(),
                force: false,
            })
            .await
            .expect("mode-2 abandon");
        assert!(out.nodes_removed >= 1, "the mode-2 working node was wiped");
        assert!(
            out.restored_paths.is_empty(),
            "a file-less session restores no paths"
        );
        assert!(
            out.registry_cleared,
            "abandon cleared the bound session's band pin (registry path exercised)"
        );
    }

    /// Mode-2 `add_node` params for the CR crash-recovery tests — a graph-only
    /// working-band mint over a trusted repo path (no file leg, no bage fixture).
    fn cr_add_node(repo_path: &str, artifact_id: &str, segment: &str) -> GraphEditAddNodeParams {
        GraphEditAddNodeParams {
            repo_path: repo_path.to_string(),
            corpus: false,
            artifact_id: Some(artifact_id.to_string()),
            branch: Some("main".into()),
            segment: segment.to_string(),
            kind: "doc.Note".into(),
            name: "n".into(),
            content: None,
        }
    }

    /// CR ACCEPTANCE (a)+(b) — the kill-mid-session simulation over TWO sequential
    /// server instances sharing ONE file-backed corpus db (a crash = dropping
    /// instance 1; the working GRAPH rows survive in the file, the in-process
    /// adopted-band set does NOT). Instance 2, booting empty:
    /// (a) its FIRST edit against the stranded band is a typed `StaleWorkingBand`
    ///     (never a silent continuation);
    /// (b) `hylla_gdd_resume` adopts the band, the next same-node edit lands at
    ///     `max_seq + 1` (StaleSeq CAS, never a re-mint from 1), and
    ///     `hylla_gdd_commit` promotes the WHOLE band (pre-crash + resumed rows).
    #[tokio::test]
    async fn tools_gdd_stale_band_refuses_then_resume_continues_and_commits_whole_band() {
        let corpus_dir = tempfile::tempdir().unwrap();
        let corpus_path = corpus_dir.path().join("hylla.db");
        let gate = temp_trust().await;
        let repo = tempfile::tempdir().unwrap();
        init_git_repo_on_main(repo.path());
        let repo_path = repo.path().to_str().unwrap().to_string();
        let artifact = ArtifactRef::new("github.com/me/A", "main").unwrap();
        let meta_a = NodeIdBuilder::new(&artifact).segment("meta/a").build();

        // ---- Instance 1: open a fresh working band via a real mode-2 leg. ----
        let (band, seq_a) = {
            let storage =
                SqliteStorage::open_local(&corpus_path, hylla_model::GraphRole::Corpus, None)
                    .await
                    .unwrap();
            storage.ensure_schema().await.unwrap();
            publish_fixture_base(
                &storage,
                &ArtifactRef::new("github.com/me/A", "main").unwrap(),
            )
            .await;
            publish_fixture_base(
                &storage,
                &ArtifactRef::new("github.com/me/B", "main").unwrap(),
            )
            .await;
            let s1 = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
                .with_trust(gate.clone());
            let out = s1
                .run_add_node(cr_add_node(&repo_path, "github.com/me/A", "meta/a"))
                .await
                .expect("instance 1 opens a fresh working band");
            let s = Snapshot::new(out.snapshot);
            (s.band(), s.seq())
            // s1 "crashes" here: dropped mid-session, band left in the corpus file.
        };

        // ---- Instance 2: SAME corpus file, EMPTY adopted-band set. ----
        let storage2 =
            SqliteStorage::open_local(&corpus_path, hylla_model::GraphRole::Corpus, None)
                .await
                .unwrap();
        let s2 = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage2))
            .with_trust(gate.clone())
            .with_commit_identity(commit_identity());

        // (a) FIRST edit against the stranded band → typed StaleWorkingBand.
        let err = s2
            .run_add_node(cr_add_node(&repo_path, "github.com/me/A", "meta/b"))
            .await
            .expect_err("a restarted server must refuse the stranded band");
        match &err {
            GddToolError::StaleWorkingBand {
                band: b,
                rows,
                max_seq,
                ..
            } => {
                assert_eq!(*b, band, "reports the stranded band");
                assert!(*rows >= 1, "reports the stranded row volume");
                assert_eq!(*max_seq, seq_a, "reports the highest consumed seq");
            }
            other => panic!("expected StaleWorkingBand, got {other:?}"),
        }

        // (b) RESUME adopts the stranded band.
        let resumed = s2
            .run_gdd_resume(GddResumeParams {
                artifact_id: "github.com/me/A".into(),
                branch: "main".into(),
            })
            .await
            .expect("resume adopts the stranded band");
        assert_eq!(resumed.band, band);
        assert_eq!(resumed.max_seq, seq_a);
        assert_eq!(
            resumed.next_seq,
            seq_a + 1,
            "next edit continues at max_seq+1"
        );

        // Post-resume, editing the SAME node advances it to max_seq+1 (StaleSeq
        // CAS enforces the continuation, never a re-mint from seq 1).
        let advanced = s2
            .run_update_metadata(GraphEditUpdateMetadataParams {
                repo_path: repo_path.clone(),
                corpus: false,
                artifact_id: Some("github.com/me/A".into()),
                branch: Some("main".into()),
                node_id: meta_a.to_string(),
                name: Some("n2".into()),
                content: None,
            })
            .await
            .expect("post-resume edit proceeds (no stale refusal)");
        assert_eq!(
            Snapshot::new(advanced.snapshot).seq(),
            seq_a + 1,
            "the resumed edit lands at max_seq+1, never re-minting from 1"
        );

        // (b) COMMIT promotes the WHOLE band (graph-only: null git commit).
        let committed = s2
            .run_gdd_commit(commit_params(&artifact, &repo_path))
            .await
            .expect("commit promotes the resumed band");
        assert!(
            committed.commit.is_none(),
            "a mode-2-only session promotes graph-only (no git commit)"
        );
        // The whole band promoted: the pre-crash node is now committed at HEAD and
        // no working band remains.
        let scope = Scope::Artifact(artifact.clone());
        let head = s2
            .storage()
            .get_node(&scope, &meta_a)
            .await
            .expect("promoted");
        assert!(
            !head.version.version_start.is_working(),
            "the resumed node promoted to a committed snapshot"
        );
        assert!(
            s2.storage()
                .working_band_state(&artifact)
                .await
                .unwrap()
                .is_none(),
            "no working band survives the commit"
        );
    }

    /// MINOR band-ahead residual (sol r3 re-QA): a stranded working band `N` whose
    /// committed head has advanced PAST it (`head_band > band` — the mode-2-only
    /// crash whose clean git tree passed the dirty gate, then a re-ingest promoted
    /// the artifact) is a NON-continuable resume. `hylla_gdd_resume` must fail LOUD
    /// with `StrandedBandBehindHead` naming both bands + the single coherent remedy
    /// (abandon) — NEVER report a `next_seq` for band `N` while the next edit would
    /// mint at `head_band` and self-refuse on its second edit (NO SILENT CAPS).
    #[tokio::test]
    async fn tools_gdd_resume_rejects_a_stranded_band_behind_committed_head() {
        use hylla_storage::ArtifactMeta;
        let repo = tempfile::tempdir().unwrap();
        init_git_repo_on_main(repo.path());
        let repo_path = repo.path().to_str().unwrap().to_string();
        let artifact = ArtifactRef::new("github.com/me/A", "main").unwrap();

        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        publish_fixture_base(&storage, &artifact).await;
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage.clone()))
            .with_trust(temp_trust().await);

        // Strand a mode-2 working band at band 1 (fresh artifact, head 0 → working(1)).
        let out = server
            .run_add_node(cr_add_node(&repo_path, "github.com/me/A", "meta/a"))
            .await
            .expect("opens a fresh working band");
        let stranded = Snapshot::new(out.snapshot);
        assert_eq!(stranded.band(), 1, "stranded band is 1");

        // A re-ingest advances the committed HEAD past the stranded band WITHOUT
        // promoting its working rows (external-commit / re-ingest path): head → 2.
        storage
            .upsert_artifact(
                &artifact,
                &ArtifactMeta {
                    display_name: "A".into(),
                    latest_version: Snapshot::committed(2).unwrap(),
                    split_label: None,
                    structural_only: false,
                },
            )
            .await
            .expect("committed head advances to band 2, leaving band-1 rows stranded");

        // Resume must fail loud — the stranded band sits behind head, non-continuable.
        let err = server
            .run_gdd_resume(GddResumeParams {
                artifact_id: "github.com/me/A".into(),
                branch: "main".into(),
            })
            .await
            .expect_err("resume refuses a band behind committed head");
        match &err {
            GddToolError::StrandedBandBehindHead {
                band,
                head_band,
                rows,
                ..
            } => {
                assert_eq!(*band, 1, "names the stranded band");
                assert_eq!(*head_band, 2, "names the advanced committed head band");
                assert!(*rows >= 1, "names the orphaned row volume");
            }
            other => panic!("expected StrandedBandBehindHead, got {other:?}"),
        }
    }

    /// CR ACCEPTANCE (c) — the ABANDON remedy: a restarted server refuses the
    /// stranded band, and `hylla_gdd_abandon` discards it clean (working rows
    /// wiped), after which a fresh edit opens a new band normally.
    #[tokio::test]
    async fn tools_gdd_stale_band_abandon_discards_it_clean() {
        let corpus_dir = tempfile::tempdir().unwrap();
        let corpus_path = corpus_dir.path().join("hylla.db");
        let gate = temp_trust().await;
        let repo = tempfile::tempdir().unwrap();
        init_git_repo_on_main(repo.path());
        let repo_path = repo.path().to_str().unwrap().to_string();
        let artifact = ArtifactRef::new("github.com/me/A", "main").unwrap();

        // Instance 1 opens a band, then "crashes".
        {
            let storage =
                SqliteStorage::open_local(&corpus_path, hylla_model::GraphRole::Corpus, None)
                    .await
                    .unwrap();
            storage.ensure_schema().await.unwrap();
            publish_fixture_base(
                &storage,
                &ArtifactRef::new("github.com/me/A", "main").unwrap(),
            )
            .await;
            publish_fixture_base(
                &storage,
                &ArtifactRef::new("github.com/me/B", "main").unwrap(),
            )
            .await;
            let s1 = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
                .with_trust(gate.clone());
            s1.run_add_node(cr_add_node(&repo_path, "github.com/me/A", "meta/a"))
                .await
                .expect("instance 1 opens a working band");
        }

        // Instance 2 refuses the stranded band...
        let storage2 =
            SqliteStorage::open_local(&corpus_path, hylla_model::GraphRole::Corpus, None)
                .await
                .unwrap();
        let s2 = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage2))
            .with_trust(gate.clone());
        let err = s2
            .run_add_node(cr_add_node(&repo_path, "github.com/me/A", "meta/b"))
            .await
            .expect_err("stranded band refused");
        assert!(matches!(err, GddToolError::StaleWorkingBand { .. }));

        // ...then ABANDON discards it clean.
        let out = s2
            .run_gdd_abandon(GddAbandonParams {
                repo_path: repo_path.clone(),
                artifact_id: "github.com/me/A".into(),
                branch: "main".into(),
                force: false,
            })
            .await
            .expect("abandon discards the stranded band");
        assert!(out.nodes_removed >= 1, "the stranded working row was wiped");
        assert!(
            s2.storage()
                .working_band_state(&artifact)
                .await
                .unwrap()
                .is_none(),
            "abandon leaves no working band"
        );

        // Post-abandon, a fresh edit opens a NEW band without a stale refusal.
        s2.run_add_node(cr_add_node(&repo_path, "github.com/me/A", "meta/c"))
            .await
            .expect("a post-abandon edit opens a fresh band");
    }

    /// CR ACCEPTANCE (d) — a stranded band on ONE artifact never blocks a DIFFERENT
    /// artifact: the adopted-band set is keyed per `(artifact, branch)`, so instance
    /// 2 refuses artifact A's stranded band yet edits a fresh artifact B directly.
    #[tokio::test]
    async fn tools_gdd_stale_band_leaves_a_fresh_artifact_unaffected() {
        let corpus_dir = tempfile::tempdir().unwrap();
        let corpus_path = corpus_dir.path().join("hylla.db");
        let gate = temp_trust().await;
        let repo = tempfile::tempdir().unwrap();
        init_git_repo_on_main(repo.path());
        let repo_path = repo.path().to_str().unwrap().to_string();
        let repo_b = tempfile::tempdir().unwrap();
        let repo_b_path = repo_b.path().to_str().unwrap().to_string();
        for checkout in [repo.path(), repo_b.path()] {
            let root =
                Utf8PathBuf::from_path_buf(std::fs::canonicalize(checkout).unwrap()).unwrap();
            gate.db
                .trust_set(&root, TrustKind::Dir, TrustDecision::Trusted)
                .await
                .unwrap();
        }

        // Instance 1 strands a band on artifact A, then "crashes".
        {
            let storage =
                SqliteStorage::open_local(&corpus_path, hylla_model::GraphRole::Corpus, None)
                    .await
                    .unwrap();
            storage.ensure_schema().await.unwrap();
            publish_fixture_base(
                &storage,
                &ArtifactRef::new("github.com/me/A", "main").unwrap(),
            )
            .await;
            publish_fixture_base(
                &storage,
                &ArtifactRef::new("github.com/me/B", "main").unwrap(),
            )
            .await;
            let s1 = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
                .with_trust(gate.clone());
            s1.run_add_node(cr_add_node(&repo_path, "github.com/me/A", "meta/a"))
                .await
                .expect("instance 1 strands a band on A");
        }

        let storage2 =
            SqliteStorage::open_local(&corpus_path, hylla_model::GraphRole::Corpus, None)
                .await
                .unwrap();
        let s2 = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage2))
            .with_trust(gate.clone());

        // A's stranded band is refused...
        let err = s2
            .run_add_node(cr_add_node(&repo_path, "github.com/me/A", "meta/b"))
            .await
            .expect_err("A's stranded band refused");
        assert!(matches!(err, GddToolError::StaleWorkingBand { .. }));

        // B has its own trusted checkout; A's binding is not a shared-root conflict.
        s2.run_add_node(cr_add_node(&repo_b_path, "github.com/me/B", "meta/x"))
            .await
            .expect("a fresh artifact is unaffected by A's stranded band");
    }

    /// U4 finding 7 ACCEPTANCE gaps: a RIVAL identity cannot `hylla_gdd_abandon`
    /// another session's band (docstring "a rival identity cannot discard another
    /// session's band"), while the OWNING identity abandons AND clears its own pin.
    #[tokio::test]
    async fn tools_gdd_abandon_rejects_a_rival_session_identity() {
        let dir = tempfile::tempdir().unwrap();
        init_git_repo_on_main(dir.path());
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");

        let concrete = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        concrete.ensure_schema().await.expect("schema");
        publish_fixture_base(&concrete, &artifact).await;
        concrete
            .apply(ChangeSet {
                position: fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![n],
                edges: Vec::new(),
            })
            .await
            .expect("apply committed node");
        let storage: Arc<dyn hylla_storage::Storage> = Arc::new(concrete);

        // ONE shared settings.db so both servers read/write the SAME registry rows.
        let tdb = SettingsDb::open_in_memory().await.expect("settings db");
        let canon = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        tdb.trust_set(
            &Utf8PathBuf::from_path_buf(canon).unwrap(),
            TrustKind::Dir,
            TrustDecision::Trusted,
        )
        .await
        .expect("trust temp dir");
        seed_fixture_lsps(&tdb).await;

        let server_a = HyllaServer::new(bound_binding(&artifact, "sess-a"), storage.clone())
            .with_trust(TrustGate::new(tdb.clone()))
            .with_commit_identity(commit_identity());
        let server_b = HyllaServer::new(bound_binding(&artifact, "sess-b"), storage.clone())
            .with_trust(TrustGate::new(tdb.clone()))
            .with_commit_identity(commit_identity());

        // sess-a's edit BINDS the band.
        server_a
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            ))
            .await
            .expect("sess-a binds the band");

        // sess-b (rival) cannot ABANDON sess-a's band — refused BEFORE any restore.
        let err = server_b
            .run_gdd_abandon(abandon_params(&artifact, &repo(&dir)))
            .await
            .unwrap_err();
        assert!(
            matches!(err, GddToolError::SessionIdentityMismatch(_)),
            "a rival identity's abandon is refused, got {err}"
        );

        // sess-a abandons its OWN band and clears the pin.
        let out = server_a
            .run_gdd_abandon(abandon_params(&artifact, &repo(&dir)))
            .await
            .expect("sess-a abandons its own band");
        assert!(
            out.registry_cleared,
            "the owning identity's abandon cleared its session pin"
        );
    }

    /// sol F4 (DL-84 S2): `hylla_gdd_resume` is now session-identity gated exactly
    /// like abandon — a RIVAL identity cannot clear a LIVE session's pin and hijack
    /// its band under the guise of crash recovery. sess-a binds the band; sess-b's
    /// resume is a LOUD `SessionIdentityMismatch`; sess-a resumes its OWN band.
    #[tokio::test]
    async fn tools_gdd_resume_rejects_a_rival_session_identity() {
        let dir = tempfile::tempdir().unwrap();
        init_git_repo_on_main(dir.path());
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");

        let concrete = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        concrete.ensure_schema().await.expect("schema");
        publish_fixture_base(&concrete, &artifact).await;
        concrete
            .apply(ChangeSet {
                position: fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![n],
                edges: Vec::new(),
            })
            .await
            .expect("apply committed node");
        let storage: Arc<dyn hylla_storage::Storage> = Arc::new(concrete);

        // ONE shared settings.db so both servers read/write the SAME registry rows.
        let tdb = SettingsDb::open_in_memory().await.expect("settings db");
        let canon = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        tdb.trust_set(
            &Utf8PathBuf::from_path_buf(canon).unwrap(),
            TrustKind::Dir,
            TrustDecision::Trusted,
        )
        .await
        .expect("trust temp dir");
        seed_fixture_lsps(&tdb).await;

        let server_a = HyllaServer::new(bound_binding(&artifact, "sess-a"), storage.clone())
            .with_trust(TrustGate::new(tdb.clone()))
            .with_commit_identity(commit_identity());
        let server_b = HyllaServer::new(bound_binding(&artifact, "sess-b"), storage.clone())
            .with_trust(TrustGate::new(tdb.clone()))
            .with_commit_identity(commit_identity());

        // sess-a's edit BINDS the band (opens a working band + pins its identity).
        server_a
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            ))
            .await
            .expect("sess-a binds the band");

        // sess-b (rival) cannot RESUME sess-a's live band — refused, pin untouched.
        let err = server_b
            .run_gdd_resume(GddResumeParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
            })
            .await
            .unwrap_err();
        assert!(
            matches!(err, GddToolError::SessionIdentityMismatch(_)),
            "a rival identity's resume is refused, got {err}"
        );

        // sess-a resumes its OWN band (same identity → Matched → proceeds).
        let resumed = server_a
            .run_gdd_resume(GddResumeParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
            })
            .await
            .expect("the owning identity resumes its own band");
        assert!(resumed.rows >= 1, "resume reports the inherited rows");
    }

    /// READ REACH MUST NOT EXCEED WRITE REACH: two DISTINCT bound identities on ONE
    /// artifact/branch. sess-a's edit opens the working band; sess-b — whose own
    /// edit of the same node is refused `SessionIdentityMismatch` — must be refused
    /// the READ of those same in-flight bytes, not handed them. sess-a still reads
    /// its own band.
    #[tokio::test]
    async fn tools_gdd_read_rejects_a_rival_session_identity() {
        let dir = tempfile::tempdir().unwrap();
        init_git_repo_on_main(dir.path());
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");

        let concrete = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        concrete.ensure_schema().await.expect("schema");
        publish_fixture_base(&concrete, &artifact).await;
        concrete
            .apply(ChangeSet {
                position: fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![n],
                edges: Vec::new(),
            })
            .await
            .expect("apply committed node");
        let storage: Arc<dyn hylla_storage::Storage> = Arc::new(concrete);

        // ONE shared settings.db so both servers read/write the SAME registry rows.
        let tdb = SettingsDb::open_in_memory().await.expect("settings db");
        let canon = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        tdb.trust_set(
            &Utf8PathBuf::from_path_buf(canon).unwrap(),
            TrustKind::Dir,
            TrustDecision::Trusted,
        )
        .await
        .expect("trust temp dir");
        seed_fixture_lsps(&tdb).await;

        let server_a = HyllaServer::new(bound_binding(&artifact, "sess-a"), storage.clone())
            .with_trust(TrustGate::new(tdb.clone()))
            .with_commit_identity(commit_identity());
        let server_b = HyllaServer::new(bound_binding(&artifact, "sess-b"), storage.clone())
            .with_trust(TrustGate::new(tdb.clone()))
            .with_commit_identity(commit_identity());

        // sess-a's edit BINDS the band and puts live bytes on disk.
        server_a
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            ))
            .await
            .expect("sess-a binds the band");

        // sess-b's WRITE is refused — the reach the read must not exceed.
        let write_err = server_b
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { panic() }".into(),
                },
            ))
            .await
            .unwrap_err();
        assert!(
            matches!(write_err, GddToolError::SessionIdentityMismatch(_)),
            "rival write refused, got {write_err}"
        );

        // ...so sess-b's READ of the same band is refused identically.
        let read_err = server_b
            .run_gdd_read(read_params(&artifact, &id.to_string()))
            .await
            .unwrap_err();
        assert!(
            matches!(read_err, GddToolError::SessionIdentityMismatch(_)),
            "rival read refused, got {read_err}"
        );

        // The OWNING identity still reads its own in-flight bytes.
        let mine = server_a
            .run_gdd_read(read_params(&artifact, &id.to_string()))
            .await
            .expect("the band owner reads its own band");
        assert_eq!(mine.text, "func a() { return }");
    }

    /// The locator-less whole-file arm is a GDD surface like any other: with NO
    /// path to canonicalize it still owes a trust decision, so a serve whose trust
    /// table holds no usable `Trusted` root is refused instead of being handed HEAD
    /// content. A trusted root makes the same read succeed (accept-vs-control).
    #[tokio::test]
    async fn tools_gdd_read_whole_file_refuses_without_a_usable_trusted_root() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go").build();
        let whole_file = || {
            let mut n = node(id.clone(), scope.clone(), "unused", "file.Source");
            n.core.locator = None;
            n.core.content = Some(SRC.to_string());
            n
        };
        let untrusted = server_with(whole_file(), scope.clone(), ScopeBinding::unrestricted())
            .await
            .with_trust(empty_trust().await);

        let err = untrusted
            .run_gdd_read(read_params(&artifact, &id.to_string()))
            .await
            .expect_err("no trusted root — the whole-file read must refuse");
        assert!(
            matches!(
                err,
                GddToolError::Scope(McpError::UntrustedRepo {
                    reason: Untrusted::NoFolderOnRecord,
                    ..
                })
            ),
            "untrusted whole-file read refused, got {err}"
        );

        // CONTROL: the same node, same params, with a trusted root wired.
        let ok = server_with(whole_file(), scope.clone(), ScopeBinding::unrestricted())
            .await
            .run_gdd_read(read_params(&artifact, &id.to_string()))
            .await
            .expect("trusted whole-file read");
        assert_eq!(ok.text, SRC);
    }

    /// A locator-less refusal tells the truth about who is asked: with the
    /// artifact's checkout on record the owner gets a request for it and the
    /// message says so; a denial of that checkout names the settings undo; a
    /// server with no settings.db says trust cannot be checked.
    #[tokio::test]
    async fn a_locator_less_refusal_asks_about_the_recorded_checkout() {
        let dir = tempfile::tempdir().unwrap();
        let root = Utf8PathBuf::from_path_buf(std::fs::canonicalize(dir.path()).unwrap()).unwrap();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("book.pdf").build();
        let page = || {
            let mut n = node(id.clone(), scope.clone(), "unused", "file.Source");
            n.core.locator = None;
            n.core.content = Some(SRC.to_string());
            n
        };

        let db = SettingsDb::open_in_memory().await.expect("settings db");
        db.artifact_root_set(
            artifact.artifact_id.as_str(),
            artifact.branch.as_str(),
            &root,
        )
        .await
        .expect("record the checkout");
        let server = server_with(page(), scope.clone(), ScopeBinding::unrestricted())
            .await
            .with_trust(TrustGate::new(db.clone()));
        let err = server
            .run_gdd_read(read_params(&artifact, &id.to_string()))
            .await
            .expect_err("no trusted folder — refused");
        assert_eq!(
            err.to_string(),
            format!(
                "trust-required: `{root}` has no trust decision yet. The owner is asked in the Hylla app; retry once it is trusted."
            )
        );
        let pending: Vec<_> = db
            .trust_requests_pending()
            .await
            .unwrap()
            .into_iter()
            .map(|r| r.path)
            .collect();
        assert_eq!(pending, vec![root.clone()]);

        db.trust_set(&root, TrustKind::Repo, TrustDecision::Denied)
            .await
            .unwrap();
        let err = server
            .run_gdd_read(read_params(&artifact, &id.to_string()))
            .await
            .expect_err("denied checkout — refused");
        assert!(
            matches!(
                &err,
                GddToolError::Scope(McpError::UntrustedRepo {
                    reason: Untrusted::Denied,
                    path,
                }) if path == root.as_str()
            ),
            "{err}"
        );
        assert!(db.trust_requests_pending().await.unwrap().is_empty());

        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        publish_fixture_base(&storage, &self::artifact()).await;
        storage
            .apply(ChangeSet {
                position: fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![page()],
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        let storeless = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));
        let err = storeless
            .run_gdd_read(read_params(&artifact, &id.to_string()))
            .await
            .expect_err("no settings.db — refused");
        assert!(
            matches!(
                err,
                GddToolError::Scope(McpError::UntrustedRepo {
                    reason: Untrusted::NoTrustStore,
                    ..
                })
            ),
            "{err}"
        );
    }

    /// sol F5 (CR ACCEPTANCE (a), PRODUCTION SHAPE): a BOUND serve that crashes
    /// mid-session leaves its working band AND its session-identity pin in the
    /// SHARED `settings.db`. A restart under the SAME lagom-pinned identity (the
    /// real recovery shape — the policy re-mints the same fixed identity) MUST
    /// surface the typed `StaleWorkingBand` (+ resume|abandon remedies), NOT have
    /// it masked by `SessionIdentityMismatch`: `enforce_write_session` MATCHES the
    /// retained pin (inert guard) → `guard_fresh_or_adopted_band` fires. Closes the
    /// finding that the wire contract was only exercised on UNBOUND fresh-db
    /// servers, never the bound shape production actually runs.
    #[tokio::test]
    async fn tools_gdd_stale_band_surfaces_under_a_bound_same_identity_restart() {
        let dir = tempfile::tempdir().unwrap();
        init_git_repo_on_main(dir.path());
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");

        let concrete = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        concrete.ensure_schema().await.expect("schema");
        publish_fixture_base(&concrete, &artifact).await;
        concrete
            .apply(ChangeSet {
                position: fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![n],
                edges: Vec::new(),
            })
            .await
            .expect("apply committed node");
        let storage: Arc<dyn hylla_storage::Storage> = Arc::new(concrete);

        // ONE shared settings.db: the crashed session's pin persists the restart.
        let tdb = SettingsDb::open_in_memory().await.expect("settings db");
        let canon = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        tdb.trust_set(
            &Utf8PathBuf::from_path_buf(canon).unwrap(),
            TrustKind::Dir,
            TrustDecision::Trusted,
        )
        .await
        .expect("trust temp dir");
        seed_fixture_lsps(&tdb).await;

        // Instance 1 (bound, sess-a): edit opens a working band + pins, then crashes.
        {
            let s1 = HyllaServer::new(bound_binding(&artifact, "sess-a"), storage.clone())
                .with_trust(TrustGate::new(tdb.clone()))
                .with_commit_identity(commit_identity());
            s1.run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            ))
            .await
            .expect("sess-a opens a working band");
            // s1 dropped here: working band + pin survive in the shared dbs.
        }

        // Instance 2 (bound, SAME sess-a identity — policy re-mint), EMPTY adopted set.
        let s2 = HyllaServer::new(bound_binding(&artifact, "sess-a"), storage.clone())
            .with_trust(TrustGate::new(tdb.clone()))
            .with_commit_identity(commit_identity());
        let err = s2
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return 0 }".into(),
                },
            ))
            .await
            .unwrap_err();
        match &err {
            GddToolError::StaleWorkingBand { rows, .. } => {
                assert!(*rows >= 1, "reports the stranded rows + remedies payload");
            }
            other => panic!(
                "a bound same-identity restart must surface StaleWorkingBand \
                 (never mask it as SessionIdentityMismatch), got {other:?}"
            ),
        }

        // The remedy chains too: same-identity resume adopts the stranded band.
        let resumed = s2
            .run_gdd_resume(GddResumeParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
            })
            .await
            .expect("same-identity resume adopts the band");
        assert!(resumed.rows >= 1);
    }

    /// D7/D8 SESSION REGISTRY (DL-82(5) full equality): two BOUND servers sharing
    /// one storage + one settings.db but PINNED to DIFFERENT session identities —
    /// the first identity's edit binds the band; the SECOND (rival) identity's
    /// write to the SAME band is a LOUD `SessionIdentityMismatch` BEFORE any
    /// mutation (the DL-84 S2 cross-shadow-session clobber), while the FIRST
    /// identity continues freely.
    #[tokio::test]
    async fn tools_gdd_write_rejects_a_rival_session_identity_on_the_same_band() {
        let dir = tempfile::tempdir().unwrap();
        init_git_repo_on_main(dir.path());
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");

        // Shared storage (ensure_schema on the concrete type BEFORE the dyn coerce).
        let concrete = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        concrete.ensure_schema().await.expect("schema");
        publish_fixture_base(&concrete, &artifact).await;
        concrete
            .apply(ChangeSet {
                position: fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![n],
                edges: Vec::new(),
            })
            .await
            .expect("apply committed node");
        let storage: Arc<dyn hylla_storage::Storage> = Arc::new(concrete);

        // ONE shared settings.db so both servers read/write the SAME registry rows.
        let tdb = SettingsDb::open_in_memory().await.expect("settings db");
        let canon = std::fs::canonicalize(std::env::temp_dir()).unwrap();
        tdb.trust_set(
            &Utf8PathBuf::from_path_buf(canon).unwrap(),
            TrustKind::Dir,
            TrustDecision::Trusted,
        )
        .await
        .expect("trust temp dir");
        seed_fixture_lsps(&tdb).await;

        let server_a = HyllaServer::new(bound_binding(&artifact, "sess-a"), storage.clone())
            .with_trust(TrustGate::new(tdb.clone()));
        let server_b = HyllaServer::new(bound_binding(&artifact, "sess-b"), storage.clone())
            .with_trust(TrustGate::new(tdb.clone()));

        // sess-a's first write BINDS the band to identity sess-a.
        server_a
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            ))
            .await
            .expect("sess-a binds the band");

        // sess-b (a RIVAL identity) writing the SAME band is refused LOUD.
        let err = server_b
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { rival }".into(),
                },
            ))
            .await
            .unwrap_err();
        match err {
            GddToolError::SessionIdentityMismatch(info) => {
                assert_eq!(info.bound_session.as_deref(), Some("sess-a"));
                assert_eq!(info.presented_session.as_deref(), Some("sess-b"));
            }
            other => panic!("expected SessionIdentityMismatch, got {other}"),
        }

        // sess-a CONTINUES (its identity matches the pin — a legitimate re-write).
        server_a
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return 2 }".into(),
                },
            ))
            .await
            .expect("sess-a's own continuation is accepted");
    }

    /// DIRTY TREE: a path dirty OUTSIDE the session set is a LOUD reject listing
    /// it, promoting NOTHING (zero-mutation witness) — and `allow_dirty:true`
    /// commits anyway, staging ONLY the session path (the stray file is never
    /// laundered into the commit tree).
    #[tokio::test]
    async fn tools_gdd_commit_rejects_dirty_tree_outside_session_then_allow_dirty_stages_session_only()
     {
        let (server, dir, artifact, _id) = commit_fixture().await;
        std::fs::write(dir.path().join("stray.txt"), "unreviewed").unwrap();

        let err = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .unwrap_err();
        match &err {
            GddToolError::DirtyTree { paths } => {
                assert_eq!(
                    paths,
                    &["stray.txt".to_string()],
                    "lists exactly the stray path"
                )
            }
            other => panic!("expected DirtyTree, got {other}"),
        }
        // Zero-mutation: only the full-ingest baseline remains published.
        assert!(
            server
                .storage()
                .snapshot_versions(&artifact)
                .await
                .unwrap()
                .iter()
                .map(|m| m.snapshot)
                .collect::<Vec<_>>()
                == vec![Snapshot::committed(1).unwrap()],
            "a dirty reject preserves only the published baseline"
        );

        // allow_dirty commits, staging only the session path.
        let out = server
            .run_gdd_commit(GddCommitParams {
                allow_dirty: true,
                ..commit_params(&artifact, &repo(&dir))
            })
            .await
            .expect("allow_dirty commit");
        assert_eq!(out.ordinal, 2);
        let grepo = gix::open(dir.path()).unwrap();
        let tree = grepo.head_commit().unwrap().tree().unwrap();
        assert!(
            tree.find_entry("main.go").is_some(),
            "session path committed"
        );
        assert!(
            tree.find_entry("stray.txt").is_none(),
            "the stray dirty path is NEVER laundered into the commit"
        );
    }

    /// UNSET IDENTITY: with no wired [`crate::CommitIdentity`], the commit leg
    /// fails LOUD (`CommitIdentityUnset`) BEFORE any git or promote write — never
    /// a gitconfig default. Zero-mutation witness.
    #[tokio::test]
    async fn tools_gdd_commit_unset_identity_fails_loud_zero_mutation() {
        // commit_fixture wires an identity; rebuild the same fixture WITHOUT one.
        let dir = tempfile::tempdir().unwrap();
        init_git_repo_on_main(dir.path());
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        // NOTE: no `.with_commit_identity(...)`.
        let server = server_with(n, scope, ScopeBinding::unrestricted()).await;
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            ))
            .await
            .expect("edit");

        let err = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .unwrap_err();
        assert!(
            matches!(err, GddToolError::CommitIdentityUnset),
            "unset identity fails loud, got {err}"
        );
        // Zero-mutation: no promote, and no git commit (HEAD still unborn).
        assert!(
            server
                .storage()
                .snapshot_versions(&artifact)
                .await
                .unwrap()
                .is_empty()
        );
        assert!(
            fixture_head_unchanged(&server, &artifact, &repo(&dir)).await,
            "no commit was created"
        );
    }

    /// ORPHAN + RETRY IDEMPOTENCE: a git commit that landed BEFORE its promote
    /// (the orphan window) is idempotently recoverable — a retry finds the tree
    /// unchanged, REUSES the orphaned hash (never recommits), and the write-once
    /// mapping records on the retry's promote. Simulated by driving the git leg
    /// directly (promote skipped), then invoking the full tool.
    #[tokio::test]
    async fn tools_gdd_commit_orphan_retry_reuses_hash_and_promotes_idempotently() {
        let (server, dir, artifact, _id) = commit_fixture().await;

        // Orphan: one commit extends the published base; promotion does not run.
        // The direct git call isolates that crash window.
        let session = vec![SessionPath::Upsert {
            rel: Utf8PathBuf::from("main.go"),
            expected_raw_hash: HashHex::parse(RAW_HASH).unwrap(),
        }];
        let hash = git_commit_session(
            &repo(&dir),
            artifact.branch.as_str(),
            &session,
            false,
            &commit_identity(),
            "orphan",
            HeadMappingCtx {
                recorded_hashes: &std::collections::BTreeSet::new(),
            },
        )
        .expect("orphan git commit")
        .hash;
        assert!(
            server
                .storage()
                .snapshot_versions(&artifact)
                .await
                .unwrap()
                .iter()
                .map(|m| m.snapshot)
                .collect::<Vec<_>>()
                == vec![Snapshot::committed(1).unwrap()],
            "only the baseline is mapped; orphan promotion has not run"
        );

        // Retry publishes the existing orphan, not a nonexistent next commit.
        let mut retry = commit_params(&artifact, &repo(&dir));
        retry.publication_position.git_ordinal = git_tip(&repo(&dir)).map(|(_, ordinal)| ordinal);
        let out = server.run_gdd_commit(retry).await.expect("retry commit");
        assert_eq!(
            out.commit.as_deref(),
            Some(hash.as_str()),
            "retry REUSES the orphaned commit, never mints a duplicate"
        );
        assert_eq!(out.ordinal, 2, "the band promotes on the retry");

        // Exactly one commit extends the published baseline: no duplicate retry.
        let grepo = gix::open(dir.path()).unwrap();
        let head = grepo.head_commit().unwrap();
        assert_eq!(head.id().to_string(), hash);
        assert_eq!(
            git_tip(&repo(&dir)).unwrap().1,
            2,
            "baseline plus orphan only"
        );
    }

    /// F6 (sol r2): on the REUSE path (edit-then-revert → target tree == base
    /// tree), `git_commit_session` must NOT rewrite the worktree index. Before the
    /// fix, the unconditional `index_from_tree(base)` reset DESTROYED a user's
    /// session-path staged content — a staged `v2` while the disk reverted to `v1`
    /// — the moment the commit leg ran, BEFORE `run_gdd_commit` even returned the
    /// `NoOpSession` reject. Driven at the git leg directly for determinism.
    #[tokio::test]
    async fn tools_gdd_commit_reuse_path_preserves_staged_index_content() {
        let dir = tempfile::tempdir().unwrap();
        init_git_repo_on_main(dir.path());
        let f = dir.path().join("main.go");
        std::fs::write(&f, SRC).unwrap(); // v1 (hash == RAW_HASH)

        // Mint the initial commit of main.go=v1 (unborn parent → parentless first
        // commit); the MINT path (`!reuse`) stages v1 into the index.
        let session_v1 = vec![SessionPath::Upsert {
            rel: Utf8PathBuf::from("main.go"),
            expected_raw_hash: HashHex::parse(RAW_HASH).unwrap(),
        }];
        let out1 = git_commit_session(
            &repo(&dir),
            "main",
            &session_v1,
            false,
            &commit_identity(),
            "v1",
            HeadMappingCtx {
                recorded_hashes: &std::collections::BTreeSet::new(),
            },
        )
        .expect("mint v1 commit");
        assert!(!out1.reused_head, "first commit is a MINT");

        // User STAGES a v2 of main.go into the index WITHOUT committing (disk stays
        // v1): build a v2 tree and refresh the index to it.
        let grepo = gix::open(dir.path()).unwrap();
        let base = grepo.head_commit().unwrap().tree_id().unwrap().detach();
        let blob_v2 = grepo
            .write_blob(b"package main\n\nfunc a() { return 2 }\n")
            .unwrap()
            .detach();
        let mut editor = grepo.edit_tree(base).unwrap();
        editor
            .upsert("main.go", gix::object::tree::EntryKind::Blob, blob_v2)
            .unwrap();
        let tree_v2 = editor.write().unwrap().detach();
        grepo
            .index_from_tree(&tree_v2)
            .unwrap()
            .write(gix::index::write::Options::default())
            .unwrap();

        // Precondition: the index stages v2 (blob_v2) while disk is still v1.
        let staged_before = {
            let idx = grepo.open_index().unwrap();
            idx.entries()
                .iter()
                .find(|e| e.path(&idx) == "main.go")
                .expect("main.go staged")
                .id
        };
        assert_eq!(
            staged_before, blob_v2,
            "v2 is staged before the reuse commit"
        );

        // REUSE commit: disk == v1 == base tree → tree == base → reuse. With F6 the
        // index is left UNTOUCHED, so the staged v2 SURVIVES.
        let mut recorded = std::collections::BTreeSet::new();
        recorded.insert(out1.hash.clone());
        let out2 = git_commit_session(
            &repo(&dir),
            "main",
            &session_v1,
            false,
            &commit_identity(),
            "revert-noop",
            HeadMappingCtx {
                recorded_hashes: &recorded,
            },
        )
        .expect("reuse commit");
        assert!(out2.reused_head, "unchanged tree REUSES HEAD (no mint)");

        let staged_after = {
            let idx = grepo.open_index().unwrap();
            idx.entries()
                .iter()
                .find(|e| e.path(&idx) == "main.go")
                .expect("main.go still staged")
                .id
        };
        assert_eq!(
            staged_after, blob_v2,
            "the reuse-path commit PRESERVED the user's staged v2 (F6: no index reset)"
        );
    }

    /// F5 (sol r2), EXECUTED remediation coverage: a `commit_as` that fails AFTER
    /// the pre-commit `index_from_tree(target)` refresh MUST roll the worktree index
    /// back to HEAD's committed `base` tree — so the never-committed session tree is
    /// NOT left staged for a later manual `git commit` to land OUTSIDE Hylla. The
    /// failure is REAL, not mocked: pre-creating the `refs/heads/main.lock` ref lock
    /// makes gix's ref-edit transaction fail AFTER the commit object + index write.
    /// Asserts (1) the typed `Git{stage:"commit"}` with HEAD unmoved, and (2) the
    /// index main.go entry rolled back to the committed v1 blob — NOT the v2 the
    /// mint-path refresh staged (the exact residue [`restore_index_best_effort`]
    /// undoes; before the fix this stayed v2).
    #[tokio::test]
    async fn tools_gdd_commit_index_rolls_back_when_commit_as_fails() {
        let dir = tempfile::tempdir().unwrap();
        init_git_repo_on_main(dir.path());
        let f = dir.path().join("main.go");
        std::fs::write(&f, SRC).unwrap(); // v1 (hash == RAW_HASH)

        // Mint the base commit main.go=v1 (parentless first commit); HEAD = H1.
        let session = vec![SessionPath::Upsert {
            rel: Utf8PathBuf::from("main.go"),
            expected_raw_hash: HashHex::parse(RAW_HASH).unwrap(),
        }];
        let out1 = git_commit_session(
            &repo(&dir),
            "main",
            &session,
            false,
            &commit_identity(),
            "v1",
            HeadMappingCtx {
                recorded_hashes: &std::collections::BTreeSet::new(),
            },
        )
        .expect("mint v1 base commit");
        let v1_blob = gix::open(dir.path())
            .unwrap()
            .write_blob(SRC.as_bytes())
            .unwrap()
            .detach();

        // A tree-CHANGING edit (v2 on disk) → the MINT path refreshes the index to
        // the v2 target tree BEFORE commit_as.
        std::fs::write(&f, "package main\n\nfunc a() { return 2 }\n").unwrap();

        // Force commit_as to fail AFTER the index refresh: pre-create the branch ref
        // lock so gix's ref-edit transaction cannot acquire it (the commit object +
        // index are already written by then, so the failure is strictly post-refresh).
        std::fs::write(dir.path().join(".git/refs/heads/main.lock"), b"").unwrap();

        // Record H1 so the unmapped-head guard is satisfied and we reach the index
        // refresh + commit_as (the guard would otherwise reject before either).
        let mut recorded = std::collections::BTreeSet::new();
        recorded.insert(out1.hash.clone());
        let err = git_commit_session(
            &repo(&dir),
            "main",
            &session,
            false,
            &commit_identity(),
            "v2",
            HeadMappingCtx {
                recorded_hashes: &recorded,
            },
        )
        .expect_err("a pre-created ref lock makes commit_as fail post-index-refresh");
        assert!(
            matches!(
                err,
                GddToolError::Git {
                    stage: "commit",
                    ..
                }
            ),
            "post-refresh commit_as failure surfaces as Git{{stage:commit}}, got {err}"
        );

        // (1) HEAD did NOT advance — the commit never landed on the branch.
        assert_eq!(
            gix::open(dir.path())
                .unwrap()
                .head_commit()
                .unwrap()
                .id()
                .to_string(),
            out1.hash,
            "HEAD stays at the v1 base commit"
        );

        // (2) The index rolled BACK to base: main.go stages the committed v1 blob,
        // NOT the never-committed v2 the mint-path refresh wrote. Without the F5
        // restore this reads v2 — staged for a manual commit OUTSIDE Hylla.
        let staged = {
            let g = gix::open(dir.path()).unwrap();
            let idx = g.open_index().unwrap();
            idx.entries()
                .iter()
                .find(|e| e.path(&idx) == "main.go")
                .expect("main.go staged")
                .id
        };
        assert_eq!(
            staged, v1_blob,
            "F5: the failed commit rolled the index back to base (v1), never left v2 staged"
        );
    }

    /// sol r4 finding 3, EXECUTED: a BORN repo with NO `.git/index` (nothing ever
    /// staged) must have that ABSENCE restored on a `commit_as` failure — the
    /// mint-path refresh writes an index, so the rollback must DELETE it, never
    /// mint a fresh base-tree index that flips git status clean→"changes staged".
    /// Before the fix the `None` pre-index fell back to `index_from_tree(base)`,
    /// leaving a spurious index on a repo that had none.
    #[tokio::test]
    async fn tools_gdd_commit_rollback_restores_absent_index_on_born_repo() {
        let dir = tempfile::tempdir().unwrap();
        init_git_repo_on_main(dir.path());
        let f = dir.path().join("main.go");
        std::fs::write(&f, SRC).unwrap(); // v1 (hash == RAW_HASH)

        // Mint the base commit main.go=v1 — the repo is now BORN (HEAD exists).
        let session = vec![SessionPath::Upsert {
            rel: Utf8PathBuf::from("main.go"),
            expected_raw_hash: HashHex::parse(RAW_HASH).unwrap(),
        }];
        let out1 = git_commit_session(
            &repo(&dir),
            "main",
            &session,
            false,
            &commit_identity(),
            "v1",
            HeadMappingCtx {
                recorded_hashes: &std::collections::BTreeSet::new(),
            },
        )
        .expect("mint v1 base commit");

        // Simulate a born repo that never staged: remove the index the mint wrote.
        let index_path = dir.path().join(".git/index");
        std::fs::remove_file(&index_path).unwrap();
        assert!(
            !index_path.exists(),
            "precondition: born repo, index ABSENT"
        );

        // A tree-changing edit → the mint path refreshes (WRITES) the index, then
        // the pre-created ref lock forces commit_as to fail post-refresh.
        std::fs::write(&f, "package main\n\nfunc a() { return 2 }\n").unwrap();
        std::fs::write(dir.path().join(".git/refs/heads/main.lock"), b"").unwrap();

        let mut recorded = std::collections::BTreeSet::new();
        recorded.insert(out1.hash.clone());
        let err = git_commit_session(
            &repo(&dir),
            "main",
            &session,
            false,
            &commit_identity(),
            "v2",
            HeadMappingCtx {
                recorded_hashes: &recorded,
            },
        )
        .expect_err("ref lock makes commit_as fail post-index-refresh");
        assert!(
            matches!(
                err,
                GddToolError::Git {
                    stage: "commit",
                    ..
                }
            ),
            "post-refresh commit_as failure surfaces as Git{{stage:commit}}, got {err}"
        );

        // finding 3: ABSENCE restored — the rollback deleted the minted index, never
        // left a spurious base-tree index on a repo that had none.
        assert!(
            !index_path.exists(),
            "born-repo absent index restored to ABSENT after rollback (not a minted base index)"
        );
    }

    /// sol r3 finding 6, EXECUTED: a `commit_as` failure must restore the EXACT
    /// PRE-CALL index — including staged session-path content the dirty guard
    /// exempts — NOT HEAD `base`. Scenario: HEAD `v1`, the user STAGED `v2` on a
    /// session path (index-only, disk untouched), then a GDD edit wrote `v3` to
    /// disk. The mint path builds the target tree from disk (`v3`) and refreshes
    /// the index to it; a ref-lock-induced `commit_as` failure then rolls back.
    /// The rollback must land the index on the staged `v2` — the prior fix rolled
    /// to `base` (`v1`), silently DESTROYING the user's staged `v2` (the earlier
    /// test could not distinguish the two because it started index==base).
    #[tokio::test]
    async fn tools_gdd_commit_rollback_restores_staged_precall_index_not_base() {
        let dir = tempfile::tempdir().unwrap();
        init_git_repo_on_main(dir.path());
        let f = dir.path().join("main.go");
        std::fs::write(&f, SRC).unwrap(); // v1 (hash == RAW_HASH)

        // Mint the base commit main.go=v1 (parentless first commit); HEAD = v1.
        let session = vec![SessionPath::Upsert {
            rel: Utf8PathBuf::from("main.go"),
            expected_raw_hash: HashHex::parse(RAW_HASH).unwrap(),
        }];
        let out1 = git_commit_session(
            &repo(&dir),
            "main",
            &session,
            false,
            &commit_identity(),
            "v1",
            HeadMappingCtx {
                recorded_hashes: &std::collections::BTreeSet::new(),
            },
        )
        .expect("mint v1 base commit");

        // User STAGES a DISTINCT v2 into the index (disk NOT touched — index-only).
        let grepo = gix::open(dir.path()).unwrap();
        let base_tree = grepo.head_commit().unwrap().tree_id().unwrap().detach();
        let v1_blob = grepo.write_blob(SRC.as_bytes()).unwrap().detach();
        let v2_bytes = b"package main\n\nfunc a() { return 2 }\n";
        let v2_blob = grepo.write_blob(v2_bytes).unwrap().detach();
        let mut editor = grepo.edit_tree(base_tree).unwrap();
        editor
            .upsert("main.go", gix::object::tree::EntryKind::Blob, v2_blob)
            .unwrap();
        let tree_v2 = editor.write().unwrap().detach();
        grepo
            .index_from_tree(&tree_v2)
            .unwrap()
            .write(gix::index::write::Options::default())
            .unwrap();

        // A GDD edit writes v3 to DISK (a tree-changing edit → the MINT path).
        let v3_bytes = "package main\n\nfunc a() { return 3 }\n";
        std::fs::write(&f, v3_bytes).unwrap();
        let v3_blob = grepo.write_blob(v3_bytes.as_bytes()).unwrap().detach();
        // Precondition: index stages v2 (distinct from both v1 base and v3 disk).
        assert_ne!(v2_blob, v1_blob);
        assert_ne!(v2_blob, v3_blob);

        // Force commit_as to fail AFTER the index refresh (pre-created ref lock).
        std::fs::write(dir.path().join(".git/refs/heads/main.lock"), b"").unwrap();

        let mut recorded = std::collections::BTreeSet::new();
        recorded.insert(out1.hash.clone());
        let err = git_commit_session(
            &repo(&dir),
            "main",
            &session,
            false,
            &commit_identity(),
            "v3",
            HeadMappingCtx {
                recorded_hashes: &recorded,
            },
        )
        .expect_err("ref lock makes commit_as fail post-index-refresh");
        assert!(
            matches!(
                err,
                GddToolError::Git {
                    stage: "commit",
                    ..
                }
            ),
            "post-refresh commit_as failure surfaces as Git{{stage:commit}}, got {err}"
        );

        // HEAD unmoved.
        assert_eq!(
            gix::open(dir.path())
                .unwrap()
                .head_commit()
                .unwrap()
                .id()
                .to_string(),
            out1.hash,
            "HEAD stays at v1"
        );

        // The index rolled back to the PRE-CALL staged v2 — NOT base v1, NOT disk
        // v3 (finding 6: base-restore would have destroyed the staged v2).
        let staged = {
            let g = gix::open(dir.path()).unwrap();
            let idx = g.open_index().unwrap();
            idx.entries()
                .iter()
                .find(|e| e.path(&idx) == "main.go")
                .expect("main.go staged")
                .id
        };
        assert_eq!(
            staged, v2_blob,
            "rollback restored the exact pre-call staged v2, never base v1 or disk v3"
        );
    }

    /// ANTI-LAUNDERING DRIFT GATE (sol MAJOR, executed probe): an external /
    /// harness overwrite of a session file BETWEEN the GDD edit and the commit is
    /// NOT laundered into the hylla-signed commit OR the promoted snapshot. The
    /// commit re-verifies each upsert path's LIVE bytes against the working row's
    /// recorded `file_raw_hash` and fails LOUD `Drift` with ZERO mutation — the
    /// probe that showed tampered bytes reaching `git HEAD` + a promoted
    /// committed snapshot now hard-rejects.
    #[tokio::test]
    async fn tools_gdd_commit_external_tamper_of_session_file_fails_drift_zero_mutation() {
        let (server, dir, artifact, _id) = commit_fixture().await;
        let path = dir.path().join("main.go");

        // External writer clobbers the session file AFTER the edit, BEFORE commit.
        std::fs::write(
            &path,
            "EXTERNAL TAMPER -- bytes the GDD session never wrote\n",
        )
        .unwrap();

        let err = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .unwrap_err();
        assert!(
            matches!(err, GddToolError::Drift { .. }),
            "external tamper of a session upsert path fails loud Drift, got {err}"
        );

        // ZERO mutation: the baseline mapping and git tip remain unchanged.
        assert!(
            server
                .storage()
                .snapshot_versions(&artifact)
                .await
                .unwrap()
                .iter()
                .map(|m| m.snapshot)
                .collect::<Vec<_>>()
                == vec![Snapshot::committed(1).unwrap()],
            "drift reject preserves only the published baseline"
        );
        assert!(
            fixture_head_unchanged(&server, &artifact, &repo(&dir)).await,
            "drift reject creates no commit — tampered bytes never entered git history"
        );
    }

    /// ORPHAN / EXTERNAL-HEAD GUARD (sol MINOR): minting a NEW commit onto a HEAD
    /// whose hash is ABSENT from the artifact's `snapshot_versions` mapping —
    /// while a RECORDED-HASH history EXISTS — fails LOUD `UnmappedGitHead` rather
    /// than parenting a fresh version on an unmapped orphan/external commit (which
    /// would strand it from `as_of git_hash` forever). Drives the git leg directly
    /// to isolate the guard; an EMPTY recorded-hash set stays exempt (proven by the
    /// orphan-retry + hashless-history tests, which pass an empty `recorded_hashes`).
    #[tokio::test]
    async fn tools_gdd_commit_mint_onto_unmapped_head_fails_loud_zero_mutation() {
        let (server, dir, artifact, _id) = commit_fixture().await;

        // Session 1 → committed(2); HEAD = H1, recorded in the mapping.
        let out1 = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("session-1 commit");
        let h1 = out1
            .commit
            .clone()
            .expect("file-backed session-1 commit hash");
        assert_eq!(
            gix::open(dir.path())
                .unwrap()
                .head_commit()
                .unwrap()
                .id()
                .to_string(),
            h1
        );

        // A tree-changing mint onto HEAD=H1, but the passed mapping set does NOT
        // contain H1 (models an orphan/external HEAD) while history EXISTS → the
        // mint guard must fire, naming the unmapped HEAD.
        std::fs::write(
            dir.path().join("main.go"),
            "package main\n\nfunc a() { return 7 }\n",
        )
        .unwrap();
        let err = git_commit_session(
            &repo(&dir),
            artifact.branch.as_str(),
            &[SessionPath::Upsert {
                rel: Utf8PathBuf::from("main.go"),
                expected_raw_hash: HashHex::parse(RAW_HASH).unwrap(),
            }],
            false,
            &commit_identity(),
            "onto orphan",
            HeadMappingCtx {
                // A DIFFERENT hash IS recorded but H1 is NOT → HEAD looks unmapped
                // while a recorded-hash history exists → guard fires. (An EMPTY set
                // would EXEMPT — the hashless-history first-commit case, covered by
                // `..._mint_onto_external_base_with_hashless_history_succeeds`.)
                recorded_hashes: &std::collections::BTreeSet::from([
                    "0000000000000000000000000000000000000000".to_string(),
                ]),
            },
        )
        .unwrap_err();
        assert!(
            matches!(err, GddToolError::UnmappedGitHead { ref head } if *head == h1),
            "mint onto an unmapped HEAD fails loud naming it, got {err}"
        );

        // ZERO mutation: HEAD unchanged — no commit was parented on the orphan.
        let grepo = gix::open(dir.path()).unwrap();
        assert_eq!(
            grepo.head_commit().unwrap().id().to_string(),
            h1,
            "no new commit was parented on the unmapped HEAD"
        );

        // INDEX-RESIDUE (MINOR): the (4a) guard runs BEFORE `index_from_tree`, so a
        // REFUSED commit leaves the never-committed target tree OUT of the worktree
        // index — a later manual `git commit` cannot land the session tree outside
        // Hylla. Witness: the index's `main.go` blob is NOT the rejected new bytes.
        let new_blob = grepo
            .write_blob("package main\n\nfunc a() { return 7 }\n")
            .unwrap()
            .detach();
        let idx = grepo.open_index().unwrap();
        let entry = idx
            .entries()
            .iter()
            .find(|e| e.path(&idx) == "main.go")
            .expect("main.go tracked in the index");
        assert_ne!(
            entry.id, new_blob,
            "a refused UnmappedGitHead never staged the target tree into the index"
        );
    }

    /// MAJOR (re-QA false-reject): a HASHLESS-only mapping history — every row
    /// `git_hash: None` (a graph-only D5c promote / an MCP semver ingest) — must
    /// NOT arm the orphan-HEAD guard. A FIRST FILE commit onto a pre-existing
    /// EXTERNAL base (HEAD exists, NO hash recorded) MINTS onto it rather than
    /// spuriously failing `UnmappedGitHead`, which previously BRICKED the
    /// graph-only-commit-then-file-commit + MCP-semver-ingest-then-edit flows with
    /// no in-tool recovery. Drives the git leg directly with an EMPTY recorded-hash
    /// set (the shape a hashless-only history produces); the mint parents on H0.
    #[tokio::test]
    async fn tools_gdd_commit_mint_onto_external_base_with_hashless_history_succeeds() {
        let (server, dir, artifact, _id) = commit_fixture().await;

        // External base H0 (a real commit HEAD points at).
        let out0 = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("base commit");
        let h0 = out0.commit.clone().expect("base commit hash");

        // A tree-changing edit; the EMPTY recorded-hash set models a hashless-only
        // history (nothing mapped by hash) — the guard MUST stay exempt.
        std::fs::write(
            dir.path().join("main.go"),
            "package main\n\nfunc hashless() {}\n",
        )
        .unwrap();
        let out = git_commit_session(
            &repo(&dir),
            artifact.branch.as_str(),
            &[SessionPath::Upsert {
                rel: Utf8PathBuf::from("main.go"),
                expected_raw_hash: HashHex::parse(RAW_HASH).unwrap(),
            }],
            false,
            &commit_identity(),
            "onto external base, hashless history",
            HeadMappingCtx {
                recorded_hashes: &std::collections::BTreeSet::new(),
            },
        )
        .expect("empty recorded-hash set exempts the guard — mint succeeds");

        assert!(
            !out.reused_head,
            "tree changed → a fresh commit was minted, not reused"
        );
        assert_ne!(out.hash, h0, "minted a NEW commit, never reused/buried H0");
        let grepo = gix::open(dir.path()).unwrap();
        let head = grepo.head_commit().unwrap();
        assert_eq!(head.id().to_string(), out.hash);
        assert_eq!(
            head.parent_ids().next().unwrap().to_string(),
            h0,
            "the mint parents ONTO the external base H0, extending its history"
        );
    }

    /// F9 REGRESSION (sol MAJOR, data-destruction): under `allow_dirty` the git leg
    /// must NOT wholesale-reset the worktree index, which would DISCARD an unrelated
    /// path's INDEX-ONLY (staged) content while its worktree copy is reverted —
    /// mutating OUTSIDE the session set. Stage `unrelated.txt`=v2 into the index
    /// (worktree stays v1), commit a `main.go`-only session with `allow_dirty:true`,
    /// then assert the index still carries v2 (survived), never HEAD's v1.
    #[tokio::test]
    async fn tools_gdd_commit_allow_dirty_preserves_unrelated_staged_only_index() {
        let dir = tempfile::tempdir().unwrap();
        init_git_repo_on_main(dir.path());
        std::fs::write(dir.path().join("main.go"), SRC).unwrap();
        std::fs::write(dir.path().join("unrelated.txt"), "v1\n").unwrap();

        // Initial commit H0 = {main.go, unrelated.txt=v1} via the SAME explicit-sig
        // gix path production uses (never a gitconfig `commit()`).
        let grepo = gix::open(dir.path()).unwrap();
        // Unborn HEAD → `head_tree_id_or_empty` yields the empty tree to build onto.
        let empty = grepo.head_tree_id_or_empty().unwrap().detach();
        let mut ed = grepo.edit_tree(empty).unwrap();
        ed.upsert(
            "main.go",
            gix::object::tree::EntryKind::Blob,
            grepo.write_blob(SRC).unwrap().detach(),
        )
        .unwrap();
        ed.upsert(
            "unrelated.txt",
            gix::object::tree::EntryKind::Blob,
            grepo.write_blob("v1\n").unwrap().detach(),
        )
        .unwrap();
        let base_tree = ed.write().unwrap().detach();
        let sig = gix::actor::SignatureRef {
            name: "Hylla Test".into(),
            email: "test@hylla.io".into(),
            time: "0 +0000",
        };
        grepo
            .commit_as(
                sig,
                sig,
                "refs/heads/main",
                "base",
                base_tree,
                Vec::<gix::ObjectId>::new(),
            )
            .unwrap();

        // Stage unrelated.txt=v2 ONLY into the index (worktree left at v1).
        let v2_blob = grepo.write_blob("v2\n").unwrap().detach();
        let mut staged = grepo.edit_tree(base_tree).unwrap();
        staged
            .upsert("unrelated.txt", gix::object::tree::EntryKind::Blob, v2_blob)
            .unwrap();
        let staged_tree = staged.write().unwrap().detach();
        grepo
            .index_from_tree(&staged_tree)
            .unwrap()
            .write(gix::index::write::Options::default())
            .unwrap();

        // Session edits ONLY main.go; commit with allow_dirty (unrelated.txt drift
        // outside the session set is the explicit escape hatch).
        std::fs::write(dir.path().join("main.go"), "package main\n\nfunc z() {}\n").unwrap();
        // `artifact().branch` is `main` — matches the checked-out branch guard.
        let branch = artifact();
        git_commit_session(
            dir.path().to_str().unwrap(),
            branch.branch.as_str(),
            &[SessionPath::Upsert {
                rel: Utf8PathBuf::from("main.go"),
                expected_raw_hash: HashHex::parse(RAW_HASH).unwrap(),
            }],
            true,
            &commit_identity(),
            "session main.go only",
            HeadMappingCtx {
                recorded_hashes: &std::collections::BTreeSet::new(),
            },
        )
        .expect("allow_dirty session commit");

        // F9: the unrelated staged-only v2 SURVIVED — the index was left untouched.
        let idx = grepo.open_index().unwrap();
        let entry = idx
            .entries()
            .iter()
            .find(|e| e.path(&idx) == "unrelated.txt")
            .expect("unrelated.txt tracked in the index");
        assert_eq!(
            entry.id, v2_blob,
            "allow_dirty preserved the unrelated staged-only content — no index reset destroyed it"
        );
    }

    /// D5c MAJOR (sol): a byte-UNCHANGED session that carries a REAL graph delta —
    /// `update_metadata` on a LOCATED node (the locator, hence disk bytes, never
    /// moves) — MUST promote, never strand. The git leg reuses HEAD's already-
    /// recorded hash (tree == base); the OLD net-no-op guard rejected this
    /// `NoOpSession` FOREVER (abandon-only escape = data loss). It now HASHLESS-
    /// promotes the genuine metadata delta: `commit` is None (no new git commit),
    /// the band advances to committed(3), and the node's new metadata is committed.
    #[tokio::test]
    async fn tools_gdd_commit_metadata_only_located_node_promotes_hashless() {
        let (server, dir, artifact, id) = commit_fixture().await;
        let scope = Scope::Artifact(artifact.clone());

        // Session 1: commit the fixture edit → committed(2), hash H recorded.
        let out1 = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("session-1 commit");
        assert_eq!(out1.ordinal, 2);
        let disk_before = std::fs::read(dir.path().join("main.go")).unwrap();

        // Session 2: update_metadata on the LOCATED node (new name + content). The
        // locator — and thus the on-disk bytes — never move.
        server
            .run_update_metadata(GraphEditUpdateMetadataParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                node_id: id.to_string(),
                name: Some("renamed a".into()),
                content: Some("grounded summary of a".into()),
            })
            .await
            .expect("metadata advance on the located node");
        assert_eq!(
            std::fs::read(dir.path().join("main.go")).unwrap(),
            disk_before,
            "update_metadata never touches disk (git tree stays == base)"
        );

        // The metadata publication retains the actual HEAD's git coordinate.
        let mut metadata_commit = commit_params(&artifact, &repo(&dir));
        metadata_commit.publication_position.git_ordinal =
            git_tip(&repo(&dir)).map(|(_, ordinal)| ordinal);
        // Commit: git reuses H (tree == base), but the metadata delta MUST promote.
        let out = server
            .run_gdd_commit(metadata_commit)
            .await
            .expect("metadata delta promotes (never the old NoOpSession strand)");
        assert_eq!(out.commit, None, "no new git commit — bytes unchanged");
        assert_eq!(out.ordinal, 3, "the metadata delta advanced the band");
        assert!(
            out.rows_promoted >= 1,
            "the metadata row re-stamped forward"
        );

        // The located node is COMMITTED at band 3 carrying the new metadata.
        let node = server.storage().get_node(&scope, &id).await.unwrap();
        assert!(
            !node.version.version_start.is_working(),
            "the byte-unchanged metadata delta promoted to committed"
        );
        assert_eq!(node.core.name.as_str(), "renamed a");
        assert_eq!(node.core.content.as_deref(), Some("grounded summary of a"));

        // committed(3) mapping is HASHLESS — no new git commit was minted.
        let maps = server.storage().snapshot_versions(&artifact).await.unwrap();
        assert_eq!(
            maps.iter()
                .find(|m| m.snapshot == Snapshot::committed(3).unwrap())
                .expect("mapping at committed(3)")
                .git_hash,
            None,
            "byte-unchanged metadata promote records no git hash"
        );
    }

    /// NIT (sol): the trust gate fires on the GRAPH-ONLY (hashless) commit path
    /// too, not only file/edit-region sessions. A mode-2-only session (add_node — a
    /// locator-less working row, zero file legs) committed through an UNTRUSTED
    /// server is refused (`Unknown`) with ZERO promote — the gate sits BEFORE the
    /// `graph_only` branch, so it applies uniformly to both commit shapes.
    #[tokio::test]
    async fn tools_gdd_commit_graph_only_untrusted_target_refused() {
        let (trusted, dir) = mode2_server().await;
        init_git_repo_on_main(dir.path());
        let trusted = trusted.with_commit_identity(commit_identity());
        let artifact = artifact();

        // TRUSTED server mints a locator-less working node (a graph-only session).
        trusted
            .run_add_node(GraphEditAddNodeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                segment: "meta/note".into(),
                kind: "doc.Note".into(),
                name: "a note".into(),
                content: Some("body".into()),
            })
            .await
            .expect("graph-only add_node");

        // UNTRUSTED server over the SAME storage (empty trust → every path Unknown)
        // commits the graph-only session → refused before the graph_only branch.
        let untrusted = HyllaServer::new(ScopeBinding::unrestricted(), trusted.storage_arc())
            .with_trust(empty_trust().await)
            .with_commit_identity(commit_identity());
        let err = untrusted
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                GddToolError::Scope(McpError::UntrustedRepo {
                    reason: Untrusted::Asked,
                    ..
                })
            ),
            "graph-only untrusted target refused, got {err}"
        );
        assert!(
            untrusted
                .storage()
                .snapshot_versions(&artifact)
                .await
                .unwrap()
                .is_empty(),
            "a trust reject promotes nothing on the graph-only path"
        );
    }

    /// NET-NO-OP INJECTIVE GUARD: a session that EDITS then REVERTS to the
    /// byte-identical committed tree leaves the git leg reusing HEAD's
    /// ALREADY-recorded hash. Promoting it would map ONE commit to TWO committed
    /// ordinals (a non-injective hash->ordinal mapping that masks `as_of
    /// git_hash` first-match resolution). It is a LOUD `NoOpSession` reject with
    /// ZERO promote — DISTINCT from orphan-retry, whose reused hash is NOT yet
    /// mapped. Locks the write-once invariant: exactly ONE mapping row still
    /// carries the hash, and no phantom committed(3) is minted.
    #[tokio::test]
    async fn tools_gdd_commit_net_no_op_rejects_and_keeps_hash_injective() {
        let (server, dir, artifact, id) = commit_fixture().await;

        // Session 1: commit the fixture edit → committed(2), hash H recorded.
        let out1 = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("session-1 commit");
        let hash = out1
            .commit
            .clone()
            .expect("file-backed session-1 commit hash");
        assert_eq!(out1.ordinal, 2);

        // Session 2: edit the node, then edit it BACK to the committed bytes so
        // the net disk == committed tree. Working rows are OPEN (band 2), but the
        // git leg finds tree == HEAD and reuses H.
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return 1 }".into(),
                },
            ))
            .await
            .expect("session-2 edit");
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            ))
            .await
            .expect("session-2 revert to the committed bytes");

        let err = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .unwrap_err();
        match &err {
            GddToolError::NoOpSession { commit, snapshot } => {
                assert_eq!(commit, &hash, "reused the already-mapped HEAD hash");
                assert_eq!(*snapshot, Snapshot::committed(2).unwrap().value());
            }
            other => panic!("expected NoOpSession, got {other}"),
        }

        // INJECTIVE: exactly ONE mapping still carries H; no phantom committed(3).
        let maps = server.storage().snapshot_versions(&artifact).await.unwrap();
        assert_eq!(
            maps.iter()
                .filter(|m| m.git_hash.as_deref() == Some(hash.as_str()))
                .count(),
            1,
            "the hash maps to exactly ONE committed ordinal (write-once)"
        );
        assert!(
            !maps
                .iter()
                .any(|m| m.snapshot == Snapshot::committed(3).unwrap()),
            "no phantom committed(3) minted by the no-op session"
        );
        // git HEAD unchanged — no second commit was minted.
        let grepo = gix::open(dir.path()).unwrap();
        assert_eq!(grepo.head_commit().unwrap().id().to_string(), hash);
    }

    /// BRANCH MISMATCH: the commit targets `branch` but the git worktree is
    /// checked out on a DIFFERENT branch — a LOUD `GitBranchMismatch` BEFORE any
    /// staging, so the promoted snapshot can never land on a git branch different
    /// from the one its hash->ordinal mapping is recorded under (graph<->git
    /// branch desync). Zero mutation: no git commit, no promote. An UNBORN target
    /// ref is fine (the guard reads the symref name, not the resolved commit).
    #[tokio::test]
    async fn tools_gdd_commit_rejects_branch_mismatch_zero_mutation() {
        let (server, dir, artifact, _id) = commit_fixture().await;
        // Flip the worktree onto an unborn `feature` branch while the commit
        // still targets the artifact's `main` — the desync the guard forbids.
        std::fs::write(dir.path().join(".git/HEAD"), "ref: refs/heads/feature\n").unwrap();

        let err = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .unwrap_err();
        match &err {
            GddToolError::GitBranchMismatch { expected, actual } => {
                assert_eq!(expected, "main", "the commit targets the artifact branch");
                assert_eq!(actual.as_deref(), Some("feature"), "worktree is on feature");
            }
            other => panic!("expected GitBranchMismatch, got {other}"),
        }
        // Zero mutation: no commit landed, nothing promoted.
        assert!(
            gix::open(dir.path()).unwrap().head_commit().is_err(),
            "feature remains unborn after the branch-mismatch reject"
        );
        let repository = gix::open(dir.path()).unwrap();
        let main = repository
            .find_reference("refs/heads/main")
            .unwrap()
            .peel_to_commit()
            .unwrap();
        let hylla_storage::IngestProducerState::Published(base) = server
            .storage()
            .ingest_producer_state(&artifact)
            .await
            .unwrap()
        else {
            panic!("published baseline")
        };
        assert!(
            matches!(base.git, hylla_storage::IngestGit::Tip { hash, .. } if hash == main.id().to_string())
        );
        assert!(
            server
                .storage()
                .snapshot_versions(&artifact)
                .await
                .unwrap()
                .iter()
                .map(|m| m.snapshot)
                .collect::<Vec<_>>()
                == vec![Snapshot::committed(1).unwrap()],
            "branch-mismatch reject preserves only the baseline"
        );
    }

    /// DETACHED HEAD: a commit onto a detached HEAD would orphan the promoted
    /// snapshot's commit on the next checkout — a LOUD `GitBranchMismatch` with
    /// `actual: None`, before any staging. The prior (main) commit's mapping
    /// stays; the detached band records NOTHING and git HEAD does not advance.
    #[tokio::test]
    async fn tools_gdd_commit_rejects_detached_head_zero_mutation() {
        let (server, dir, artifact, id) = commit_fixture().await;
        // Session 1 commits on main → a real commit exists at committed(2).
        let out1 = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("session-1 commit");
        // Detach HEAD onto that commit id (a bare object id is git's detached
        // HEAD on-disk format; head_name() then reports None).
        std::fs::write(
            dir.path().join(".git/HEAD"),
            format!(
                "{}\n",
                out1.commit
                    .as_deref()
                    .expect("file-backed session-1 commit hash")
            ),
        )
        .unwrap();
        // Session 2 opens a fresh working row on the (graph-only) main branch.
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return 1 }".into(),
                },
            ))
            .await
            .expect("session-2 edit");

        let err = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .unwrap_err();
        match &err {
            GddToolError::GitBranchMismatch { expected, actual } => {
                assert_eq!(expected, "main");
                assert_eq!(*actual, None, "a detached HEAD has no branch to land on");
            }
            other => panic!("expected GitBranchMismatch (detached), got {other}"),
        }
        // git HEAD still points at commit-1 (no new commit), and only the
        // session-1 committed(2) mapping exists — the detached band records none.
        let grepo = gix::open(dir.path()).unwrap();
        assert_eq!(
            Some(grepo.head_commit().unwrap().id().to_string()),
            out1.commit,
            "no new commit on a detached reject"
        );
        let maps = server.storage().snapshot_versions(&artifact).await.unwrap();
        assert!(
            maps.iter()
                .any(|m| m.snapshot == Snapshot::committed(2).unwrap()),
            "session-1 mapping stays"
        );
        assert!(
            !maps
                .iter()
                .any(|m| m.snapshot == Snapshot::committed(3).unwrap()),
            "the detached-HEAD band-3 records nothing"
        );
    }

    /// NOTHING TO COMMIT: a session with no open working file rows (only a
    /// committed seed) is a LOUD reject — never a phantom empty commit/version.
    /// This is also the guard that makes a DOUBLE full commit a no-op reject.
    #[tokio::test]
    async fn tools_gdd_commit_nothing_to_commit_when_no_working_file_rows() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id, scope, "main.go", "code.Function");
        let _ = path_str;
        let server = server_with(
            n,
            Scope::Artifact(artifact.clone()),
            ScopeBinding::unrestricted(),
        )
        .await
        .with_commit_identity(commit_identity());

        // No edit → no open working row.
        let err = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .unwrap_err();
        assert!(
            matches!(err, GddToolError::NothingToCommit { .. }),
            "empty working band fails loud, got {err}"
        );
    }

    /// D5c: an EDGE-ONLY session (add_edge, no file legs) promotes HASHLESS —
    /// `commit: None` (no git commit minted), the working edge re-stamps to
    /// committed(2), the mapping row carries `git_hash = None`, and a SECOND
    /// graph-only session advances head to committed(3) (N+2). No git repo is
    /// required on this path — nothing file-backed is committed.
    #[tokio::test]
    async fn tools_gdd_commit_edge_only_session_promotes_hashless() {
        let (server, dir) = mode2_server().await;
        let server = server.with_commit_identity(commit_identity());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        let to = NodeIdBuilder::new(&artifact).segment("b").build();
        seed_committed_node(&server, &scope, &from, "code.Function").await;
        seed_committed_node(&server, &scope, &to, "code.Function").await;

        let mk_edge = |kind: &str| GraphEditAddEdgeParams {
            repo_path: repo(&dir),
            corpus: false,
            artifact_id: Some(artifact.artifact_id.to_string()),
            branch: Some(artifact.branch.to_string()),
            from: from.to_string(),
            to: to.to_string(),
            edge_family: "depends_on".into(),
            relation_kind: Some(kind.to_string()),
            confidence: 0.5,
            confidence_tier: None,
        };
        server
            .run_add_edge(mk_edge("calls"))
            .await
            .expect("add_edge");

        let out = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("graph-only commit");
        assert_eq!(out.commit, None, "hashless promote mints NO git commit");
        assert_eq!(out.ordinal, 2, "working band 1 promotes to committed(2)");
        assert!(
            out.rows_promoted >= 1,
            "the working edge re-stamped forward"
        );

        // The mapping row carries git_hash = None (graph-only version boundary).
        let maps = server.storage().snapshot_versions(&artifact).await.unwrap();
        let m = maps
            .iter()
            .find(|m| m.snapshot == Snapshot::committed(2).unwrap())
            .expect("mapping recorded at committed(2)");
        assert_eq!(m.git_hash, None, "graph-only promote records no git hash");

        // A SECOND graph-only session (a DISTINCT edge identity) advances to
        // committed(3) — N+2 across two hashless promotes.
        server
            .run_add_edge(mk_edge("references"))
            .await
            .expect("second edge");
        let out2 = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("second graph-only commit");
        assert_eq!(out2.commit, None);
        assert_eq!(
            out2.ordinal, 3,
            "second graph-only session advances head to committed(3)"
        );
    }

    /// D5c: a NODE-ONLY session (add_node — a locator-less graph mint) promotes
    /// HASHLESS. Locks that a locator-less working NODE (not just an edge) is
    /// detected as a committable graph row and re-stamped to committed by the
    /// hashless promote.
    #[tokio::test]
    async fn tools_gdd_commit_node_only_session_promotes_hashless() {
        let (server, dir) = mode2_server().await;
        let server = server.with_commit_identity(commit_identity());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                segment: "meta/note".into(),
                kind: "doc.Note".into(),
                name: "a note".into(),
                content: Some("body".into()),
            })
            .await
            .expect("add_node");

        let out = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("graph-only commit");
        assert_eq!(out.commit, None, "hashless promote mints NO git commit");
        assert_eq!(out.ordinal, 2);
        assert!(
            out.rows_promoted >= 1,
            "the working node re-stamped forward"
        );

        // The minted node is now COMMITTED at band 2 (no open working row left).
        let id = NodeIdBuilder::new(&artifact).segment("meta/note").build();
        let node = server.storage().get_node(&scope, &id).await.unwrap();
        assert!(
            !node.version.version_start.is_working(),
            "graph-only node promoted to committed"
        );
        let maps = server.storage().snapshot_versions(&artifact).await.unwrap();
        assert_eq!(
            maps.iter()
                .find(|m| m.snapshot == Snapshot::committed(2).unwrap())
                .expect("mapping at committed(2)")
                .git_hash,
            None,
            "graph-only promote records no git hash"
        );
    }

    /// D5c: a session with ZERO working rows of ANY kind (empty graph, no mint)
    /// is STILL a LOUD `NothingToCommit` — the graph-row detection must never
    /// false-promote an empty band into a phantom version.
    #[tokio::test]
    async fn tools_gdd_commit_mode2_truly_empty_is_nothing_to_commit() {
        let (server, dir) = mode2_server().await;
        let server = server.with_commit_identity(commit_identity());
        let artifact = artifact();
        let err = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .unwrap_err();
        assert!(
            matches!(err, GddToolError::NothingToCommit { .. }),
            "empty session fails loud, got {err}"
        );
    }

    /// D5c contract 4: a MIXED session (a file edit + a graph-only add_node)
    /// rides ONE file commit — `commit` is `Some(hash)` (the files ARE committed)
    /// AND the promote re-stamps BOTH the file-backed row and the locator-less
    /// graph row to committed(2). Locks that graph rows ride a file commit's
    /// promote (never stranded working when files carry the commit).
    #[tokio::test]
    async fn tools_gdd_commit_mixed_session_graph_rows_ride_file_commit() {
        let (server, dir, artifact, _id) = commit_fixture().await;
        let scope = Scope::Artifact(artifact.clone());

        // A graph-only add_node in the SAME session as the fixture's file edit.
        server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                segment: "meta/note".into(),
                kind: "doc.Note".into(),
                name: "note".into(),
                content: Some("body".into()),
            })
            .await
            .expect("graph-only add_node in the file session");

        let out = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("mixed commit");
        assert!(
            out.commit.is_some(),
            "a file-backed session mints a real git commit"
        );
        assert_eq!(out.ordinal, 2);
        assert!(
            out.rows_promoted >= 2,
            "BOTH the file row and the graph row promoted, got {}",
            out.rows_promoted
        );

        // The graph-only node rode the file commit's promote to committed(2).
        let note = NodeIdBuilder::new(&artifact).segment("meta/note").build();
        let node = server.storage().get_node(&scope, &note).await.unwrap();
        assert!(
            !node.version.version_start.is_working(),
            "the graph row rode the file commit's promote"
        );
        // The mapping row carries the git hash (a file commit, NOT hashless).
        let maps = server.storage().snapshot_versions(&artifact).await.unwrap();
        assert_eq!(
            maps.iter()
                .find(|m| m.snapshot == Snapshot::committed(2).unwrap())
                .expect("mapping at committed(2)")
                .git_hash
                .as_deref(),
            out.commit.as_deref(),
            "the mixed commit's mapping carries the file commit hash"
        );
    }

    /// UNTRUSTED TARGET: the commit leg rides the same trust gate as every write
    /// leg — an unknown/untrusted repo is refused (`trust_required`) with zero
    /// mutation, mirroring the D4c contract.
    #[tokio::test]
    async fn tools_gdd_commit_untrusted_target_refused_zero_mutation() {
        let dir = tempfile::tempdir().unwrap();
        init_git_repo_on_main(dir.path());
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");

        // Seed + working row through a TRUSTED server so a working band exists...
        let trusted = server_with(n, scope.clone(), ScopeBinding::unrestricted())
            .await
            .with_commit_identity(commit_identity());
        trusted
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            ))
            .await
            .expect("edit");

        // ...then attempt the commit through a server whose trust table is EMPTY
        // (every path Unknown), sharing the SAME storage so the working row is live.
        let untrusted = HyllaServer::new(ScopeBinding::unrestricted(), trusted.storage_arc())
            .with_trust(empty_trust().await)
            .with_commit_identity(commit_identity());
        let err = untrusted
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                GddToolError::Scope(McpError::UntrustedRepo {
                    reason: Untrusted::Asked,
                    ..
                })
            ),
            "untrusted target refused, got {err}"
        );
        assert!(
            untrusted
                .storage()
                .snapshot_versions(&artifact)
                .await
                .unwrap()
                .is_empty(),
            "a trust reject promotes nothing"
        );
    }

    /// A commit-capable server over a FRESH real git worktree with a committed
    /// seed graph node that has NO worktree file: it anchors the artifact row +
    /// trust binding but never enters a commit session's path set (committed +
    /// present in BOTH the committed-head and HEAD-open reads → cancels out of the
    /// removal set-difference), so it needs no disk presence and never dirties the
    /// tree. Whole-file legs drive the actual file lifecycle on top.
    async fn commit_repo_server() -> (HyllaServer, tempfile::TempDir, ArtifactRef) {
        let dir = tempfile::tempdir().unwrap();
        init_git_repo_on_main(dir.path());
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("seed.go/a").build();
        let seed_path = dir.path().join("seed.go");
        let n = node(
            id,
            scope.clone(),
            seed_path.to_str().unwrap(),
            "code.Function",
        );
        let git = born_fixture_git(dir.path(), &[]);
        let server = server_with_base(n, scope, ScopeBinding::unrestricted(), git)
            .await
            .with_commit_identity(commit_identity());
        record_root(&server, &artifact, dir.path()).await;
        (server, dir, artifact)
    }

    /// BLOCKER (delete staging): a session whose ONLY change is a `delete_file` of
    /// a COMMITTED file MUST commit the removal. A delete closes the node at a
    /// WORKING `version_end`, invisible to a HEAD-open read — so the pre-fix path
    /// saw an empty session and fail-loud `NothingToCommit` while the working
    /// close stranded forever (and, via `allow_dirty`, a graph<->git desync where
    /// the mapped commit still carried the "deleted" file). `session_working_paths`
    /// now recovers the removal as `{committed-head paths} \ {open paths}`; the
    /// commit REMOVES del.go from the tree and the promote re-stamps the close.
    #[tokio::test]
    async fn tools_gdd_commit_delete_of_committed_file_stages_the_removal() {
        let (server, dir, artifact) = commit_repo_server().await;
        let scope = Scope::Artifact(artifact.clone());
        let del_path = "del.go".to_string();

        // Session 1: create del.go + commit → committed, present in the git tree.
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: del_path.clone(),
                    content: "package main\n".into(),
                },
            ))
            .await
            .expect("create del.go");
        let out1 = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("commit the create");
        let grepo = gix::open(dir.path()).unwrap();
        assert!(
            grepo
                .head_commit()
                .unwrap()
                .tree()
                .unwrap()
                .find_entry("del.go")
                .is_some(),
            "del.go committed into the tree"
        );

        // Session 2: delete del.go (drift-gated on its REAL raw hash), then commit.
        let del_id = NodeIdBuilder::new(&artifact)
            .segment(del_path.as_str())
            .build();
        let raw = server
            .storage()
            .get_node(&scope, &del_id)
            .await
            .unwrap()
            .core
            .locator
            .unwrap()
            .file_raw_hash
            .as_str()
            .to_string();
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: del_path.clone(),
                    expected_raw_hash: raw,
                },
            ))
            .await
            .expect("delete del.go");

        // The BLOCKER witness: a delete-only session COMMITS (never NothingToCommit)
        // and the removal lands in the tree.
        let out2 = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("commit the delete");
        assert!(out2.ordinal > out1.ordinal, "head advanced past the create");
        assert!(
            out2.restamped_closes >= 1 || out2.rows_promoted >= 1,
            "the working delete-close was promoted (not stranded)"
        );
        let grepo2 = gix::open(dir.path()).unwrap();
        assert!(
            grepo2
                .head_commit()
                .unwrap()
                .tree()
                .unwrap()
                .find_entry("del.go")
                .is_none(),
            "delete committed — del.go removed from the tree (no graph<->git desync)"
        );
    }

    /// BLOCKER (move-source staging): a `move_file` closes the SOURCE at a working
    /// `version_end` (HEAD-open-invisible) and opens the DEST. The commit must BOTH
    /// remove the source and add the destination — the source-close recovered via
    /// the same set-difference, the dest via the open working-band upsert.
    #[tokio::test]
    async fn tools_gdd_commit_move_stages_source_removal_and_dest_add() {
        let (server, dir, artifact) = commit_repo_server().await;
        let scope = Scope::Artifact(artifact.clone());
        let from_path = "a.go".to_string();
        let to_path = "b.go".to_string();

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: from_path.clone(),
                    content: "package main\n".into(),
                },
            ))
            .await
            .expect("create a.go");
        server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("commit the create");

        let from_id = NodeIdBuilder::new(&artifact)
            .segment(from_path.as_str())
            .build();
        let raw = server
            .storage()
            .get_node(&scope, &from_id)
            .await
            .unwrap()
            .core
            .locator
            .unwrap()
            .file_raw_hash
            .as_str()
            .to_string();
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::MoveFile {
                    from: from_path.clone(),
                    to: to_path.clone(),
                    expected_raw_hash: raw,
                },
            ))
            .await
            .expect("move a.go -> b.go");
        server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("commit the move");

        let grepo = gix::open(dir.path()).unwrap();
        let tree = grepo.head_commit().unwrap().tree().unwrap();
        assert!(tree.find_entry("b.go").is_some(), "move destination added");
        assert!(
            tree.find_entry("a.go").is_none(),
            "move source removed (not stranded in the tree)"
        );
    }

    /// MAJOR (executable bit): a tracked 100755 file touched by a session must be
    /// committed 100755, NOT silently down-graded to 100644 (a mode mutation of
    /// the trusted repo — and a tree!=base flip that would break orphan-retry
    /// idempotence for an unchanged executable). Unix-only (mode bits).
    #[cfg(unix)]
    #[tokio::test]
    async fn tools_gdd_commit_preserves_executable_bit() {
        use std::os::unix::fs::PermissionsExt;
        let (server, dir, artifact) = commit_repo_server().await;
        let sh = dir.path().join("run.sh");
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: "run.sh".into(),
                    content: "#!/bin/sh\necho hi\n".into(),
                },
            ))
            .await
            .expect("create run.sh");
        // Executable on disk BEFORE the commit stages it.
        std::fs::set_permissions(&sh, std::fs::Permissions::from_mode(0o755)).unwrap();

        server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("commit");
        let grepo = gix::open(dir.path()).unwrap();
        let tree = grepo.head_commit().unwrap().tree().unwrap();
        let entry = tree.find_entry("run.sh").expect("run.sh in tree");
        assert!(
            entry.mode().is_executable(),
            "the 100755 mode is preserved, never down-graded to 100644"
        );
    }

    /// NIT (fail-loud hygiene): a blank commit message is a LOUD
    /// `EmptyCommitMessage`, and a present-but-blank identity is a LOUD
    /// `CommitIdentityUnset` — both BEFORE any git/promote write (zero-mutation),
    /// never a silent empty-message / degenerate-signature commit.
    #[tokio::test]
    async fn tools_gdd_commit_blank_message_or_identity_fails_loud_zero_mutation() {
        let (server, dir, artifact) = commit_repo_server().await;
        // A real working row so the reject is the message/identity gate, not
        // NothingToCommit.
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: "f.go".into(),
                    content: "package main\n".into(),
                },
            ))
            .await
            .expect("create f.go");

        let err = server
            .run_gdd_commit(GddCommitParams {
                message: "   ".into(),
                ..commit_params(&artifact, &repo(&dir))
            })
            .await
            .unwrap_err();
        assert!(
            matches!(err, GddToolError::EmptyCommitMessage),
            "blank message fails loud, got {err}"
        );
        assert!(
            fixture_head_unchanged(&server, &artifact, &repo(&dir)).await,
            "no commit created on a blank-message reject"
        );
        assert!(
            server
                .storage()
                .snapshot_versions(&artifact)
                .await
                .unwrap()
                .iter()
                .map(|m| m.snapshot)
                .collect::<Vec<_>>()
                == vec![Snapshot::committed(1).unwrap()],
            "blank-message reject preserves only the baseline"
        );

        // Present-but-blank identity → treated as unset.
        let blank = HyllaServer::new(ScopeBinding::unrestricted(), server.storage_arc())
            .with_trust(temp_trust().await)
            .with_commit_identity(crate::CommitIdentity {
                name: "  ".into(),
                email: String::new(),
            });
        let err2 = blank
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .unwrap_err();
        assert!(
            matches!(err2, GddToolError::CommitIdentityUnset),
            "blank identity fails loud, got {err2}"
        );
    }

    /// G2 same-file cross-call serialization (SPEC §6.7.6.1): two edit_region
    /// calls racing the SAME node/file through ONE server (cloned handles
    /// share the one long-lived `Coordinator`) never interleave. bage's
    /// per-file lock (in the shared session) serializes their commits;
    /// whichever commits first lands, the loser re-resolves under the lock,
    /// finds its anchored region already rewritten, and hard-rejects — so
    /// EXACTLY one edit lands, the file is never a corrupt splice of both, and
    /// the graph advances exactly one version.
    ///
    /// The distinction G2 buys: a FRESH per-call session (the retired design)
    /// carries its own empty lock map, so both writers could splice against
    /// the same original bytes and clobber each other — the interleave this
    /// test forbids.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn tools_gdd_concurrent_same_file_edit_regions_serialize_never_interleave() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        // Seeded committed (band 0); the winning edit close+mints the working
        // successor working(1, 1) via the DL-71 first-edit leg (`apply` rejects a
        // true working seed).
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;

        let edit = |text: &'static str| {
            let server = server.clone();
            let artifact = artifact.clone();
            let id = id.clone();
            tokio::spawn(async move {
                server
                    .run_graph_edit(GraphEditParams {
                        artifact_id: artifact.artifact_id.to_string(),
                        branch: artifact.branch.to_string(),
                        leg: GraphEditLeg::EditRegion {
                            node_id: id.to_string(),
                            new_text: text.into(),
                        },
                    })
                    .await
            })
        };

        let (ra, rb) = tokio::join!(edit("func a() { return 1 }"), edit("func a() { return 2 }"));
        let ra = ra.expect("task a joins");
        let rb = rb.expect("task b joins");

        let wins = [ra.is_ok(), rb.is_ok()]
            .into_iter()
            .filter(|ok| *ok)
            .count();
        assert_eq!(wins, 1, "exactly one edit lands; the other hard-rejects");

        // The loser is a TYPED hard reject: bage's per-file lock rejects the
        // re-resolve (`RegionConflict`) after the winner rewrote the region, or
        // — if it slipped past the file leg — the graph-leg WORKING-BAND CAS
        // catches the winner's advanced seq (`WorkingAdvance`). Never a silent
        // success that interleaved.
        let loser = if ra.is_err() { ra } else { rb };
        let err = loser.unwrap_err();
        assert!(
            matches!(
                err,
                GddToolError::RegionConflict { .. } | GddToolError::WorkingAdvance { .. }
            ),
            "loser is a typed serialization reject, got {err}"
        );

        // The file is exactly ONE winner's text, never a corrupt splice.
        let live = std::fs::read_to_string(&path).unwrap();
        let landed_one =
            live.contains("func a() { return 1 }") ^ live.contains("func a() { return 2 }");
        assert!(landed_one, "file holds exactly one winner's bytes: {live}");

        // The graph advanced exactly one version — a single winning commit
        // close+minted the committed row's working successor working(1, 1).
        let updated = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            updated.version.version_start,
            Snapshot::working(1, 1).unwrap()
        );
    }

    /// SPEC §1.1.16: a write targeting a `kind` outside the caller's scope
    /// binding is rejected as `out-of-scope-write`, and neither the file nor
    /// the graph is touched.
    #[tokio::test]
    async fn tools_gdd_edit_region_rejects_an_out_of_scope_kind_and_touches_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");

        let mut binding = ScopeBinding::unrestricted();
        binding.kinds_deny = std::collections::HashSet::from([String::from("code.Function")]);
        let server = server_with(n, scope.clone(), binding).await;

        let err = server
            .run_graph_edit(GraphEditParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                leg: GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            })
            .await
            .expect_err("out-of-scope write must be rejected");

        assert!(
            matches!(err, GddToolError::Scope(McpError::OutOfScopeWrite { .. })),
            "{err}"
        );
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            SRC,
            "the untouched live file is preserved"
        );
        let unchanged = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            unchanged.version.version_start,
            Snapshot::new(1),
            "no reingest happened"
        );
    }

    /// A graph-empty server (no seeded node) for the whole-file legs, which
    /// mint / query their own nodes.
    async fn empty_server(binding: ScopeBinding) -> HyllaServer {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        publish_fixture_base(&storage, &self::artifact()).await;
        HyllaServer::new(binding, Arc::new(storage)).with_trust(temp_trust().await)
    }

    fn params(artifact: &ArtifactRef, leg: GraphEditLeg) -> GraphEditParams {
        GraphEditParams {
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            leg,
        }
    }

    fn read_params(artifact: &ArtifactRef, node_id: &str) -> GddReadParams {
        GddReadParams {
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            node_id: node_id.to_string(),
        }
    }

    /// Runs a `create_file` leg and returns the minted node id, so the
    /// delete/move tests can start from a real graphed-and-on-disk file
    /// instead of a hand-built fixture.
    async fn create(server: &HyllaServer, artifact: &ArtifactRef, path: &str, content: &str) {
        server
            .run_graph_edit(params(
                artifact,
                GraphEditLeg::CreateFile {
                    path: path.to_string(),
                    content: content.to_string(),
                },
            ))
            .await
            .expect("create leg");
    }

    // ---- L2 (DL-40) LSP refusal gate — REVERSED matrix ------------------
    // Doc-class targets (Text fallback + Markdown) are EXEMPT and PROCEED; a
    // CODE-language write leg with NO configured LSP refuses typed. `temp_trust`
    // registers `go`/`rust` but NOT `python`, so `.py` is the missing-LSP probe.

    /// L2 classification unit (DL-60 fork 8): the post-trust
    /// [`HyllaServer::lsp_gate`] EXEMPTS every doc-class target — the Text fallback
    /// (`.txt`, `LICENSE`, `Dockerfile`, `.xyz`/unregistered) AND Markdown (`.md`) —
    /// AND every CONFIG grammar (`.toml`/`.yml`/`.yaml`/`.json`/`.xml`/`Makefile`,
    /// which parse structurally through bage but need no server), PASSES a code
    /// language with a registered server (`.go`), but REFUSES a code language whose
    /// L1 row is missing (`.py` → `python`) with a typed [`McpError::LspUnavailable`]
    /// naming the language. The seeded L1 registry holds ONLY `go`/`rust`/`bash`
    /// (`seed_fixture_lsps`), so the config-grammar passes PROVE grammar-only
    /// exemption — toml/yaml/json/xml/makefile have NO registered server.
    #[tokio::test]
    async fn tools_gdd_lsp_gate_exempts_doc_and_config_and_refuses_missing_code_lsp() {
        let server = empty_server(ScopeBinding::unrestricted()).await;
        // Doc-class + config-grammar + registered-code paths PASS.
        for ok in [
            // doc-class (Text fallback + Markdown)
            "/w/notes.txt",
            "/w/LICENSE",
            "/w/Dockerfile",
            "/w/notes.xyz",
            "/w/README.md",
            // config grammars — grammar-only, NO server registered (the BLOCKER fix)
            "/w/Cargo.toml",
            "/w/ci.yml",
            "/w/compose.yaml",
            "/w/pkg.json",
            "/w/pom.xml",
            "/w/Makefile",
            // code language WITH a registered server
            "/w/main.go",
        ] {
            assert!(server.lsp_gate(ok).await.is_ok(), "{ok} must pass the gate");
        }
        // A code language with NO registered server REFUSES, naming it.
        match server.lsp_gate("/w/main.py").await {
            Err(GddToolError::Scope(McpError::LspUnavailable { path, language })) => {
                assert_eq!(path, "/w/main.py");
                assert_eq!(language, "python");
            }
            other => panic!("missing-lsp code path must refuse LspUnavailable, got {other:?}"),
        }
    }

    /// L2 acceptance (reversed): a region edit on a CODE path whose language has NO
    /// configured LSP (`.py` → `python`, unregistered) refuses with the typed
    /// `LspUnavailable` AFTER the trust gate, touching NEITHER disk (bytes
    /// unchanged) NOR graph (locator's region_hash and band intact).
    #[tokio::test]
    async fn tools_gdd_edit_region_missing_code_lsp_refuses_touching_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("mod.py");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("mod.py/a").build();
        // A byte-addressable code node whose language (`python`) has no L1 row.
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;

        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "def a(): return".into(),
                },
            ))
            .await
            .expect_err("code edit with no configured LSP must refuse");
        assert!(
            matches!(
                err,
                GddToolError::Scope(McpError::LspUnavailable { ref language, .. }) if language == "python"
            ),
            "{err:?}"
        );

        // Nothing touched: disk bytes AND the graph locator are byte-identical.
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            SRC,
            "disk untouched"
        );
        let after = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            after.core.locator.as_ref().unwrap().region_hash.as_str(),
            REGION_HASH,
            "graph locator untouched"
        );
        assert_eq!(
            after.version.version_start,
            Snapshot::new(1),
            "band untouched"
        );
    }

    /// L2 acceptance (reversed): a `create_file` on a DOC-CLASS Text path
    /// (`notes.txt`) PROCEEDS in bage whole-file mode — the file lands on disk and
    /// a `doc.File` whole-file node is minted (G12 dogfood: plain files writable).
    #[tokio::test]
    async fn tools_gdd_create_file_on_text_path_proceeds() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.txt");
        let path_str = "notes.txt".to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let server = empty_server(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: path_str.clone(),
                    content: "just some notes\n".to_string(),
                },
            ))
            .await
            .expect("doc-class text create must proceed");

        assert!(path.exists(), "text file created on disk");
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        let minted = server
            .storage()
            .get_node(&scope, &id)
            .await
            .expect("whole-file node minted");
        assert_eq!(minted.core.kind.as_str(), "doc.File", "minted as doc.File");
    }

    /// L2 acceptance (DL-60 fork 8, the BLOCKER): a `create_file` on a CONFIG
    /// grammar (`Cargo.toml` → `toml`) PROCEEDS with NO registered LSP — the seeded
    /// registry holds only `go`/`rust`/`bash`, so a code-gate would have refused.
    /// Config grammars edit grammar-only: the file lands on disk and a `file.Source`
    /// structural whole-file node is minted (Makefile/*.toml/*.yml NOT
    /// un-editable-forever).
    #[tokio::test]
    async fn tools_gdd_create_file_on_config_grammar_proceeds_without_lsp() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("Cargo.toml");
        let path_str = "Cargo.toml".to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let server = empty_server(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: path_str.clone(),
                    content: "[package]\nname = \"x\"\n".to_string(),
                },
            ))
            .await
            .expect("config-grammar create must proceed without a registered LSP");

        assert!(path.exists(), "config file created on disk");
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        let minted = server
            .storage()
            .get_node(&scope, &id)
            .await
            .expect("whole-file node minted for the config grammar");
        assert_eq!(
            minted.core.kind.as_str(),
            "file.Source",
            "config grammar mints a file.Source structural node (LSP-exempt, not doc)"
        );
    }

    /// L2 acceptance (reversed): a `create_file` on a CODE path whose language has
    /// NO configured LSP (`main.py` → `python`) refuses (`LspUnavailable`) AFTER
    /// the trust gate and BEFORE bage writes bytes — no file, no node.
    #[tokio::test]
    async fn tools_gdd_create_file_missing_code_lsp_refuses() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.py");
        let path_str = "main.py".to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let server = empty_server(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;

        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: path_str.clone(),
                    content: "def a(): pass\n".to_string(),
                },
            ))
            .await
            .expect_err("code create with no configured LSP must refuse");
        assert!(
            matches!(
                err,
                GddToolError::Scope(McpError::LspUnavailable { ref language, .. }) if language == "python"
            ),
            "{err:?}"
        );
        assert!(!path.exists(), "no file created on disk");
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        assert!(
            server.storage().get_node(&scope, &id).await.is_err(),
            "no node minted"
        );
    }

    /// L2 acceptance (c, unchanged): `delete_file` makes NO structural claim
    /// (whole-file, hash-gated) and is NOT LSP-gated — deleting a `.txt`
    /// (Text-fallback) node still works: the file unlinks and the graph row closes.
    #[tokio::test]
    async fn tools_gdd_delete_file_on_text_path_is_not_lsp_gated() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("notes.txt");
        // bage's raw_hash is content-addressed (path-independent), so a Text file
        // holding SRC has the SAME raw hash the .go fixture computed.
        std::fs::write(&path, SRC).unwrap();
        let path_str = "notes.txt".to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment(&path_str).build();
        // Seed a committed whole-file text node directly.
        let n = node(id.clone(), scope.clone(), &path_str, "doc.File");
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("delete of a text file is not lsp-gated");

        assert!(!path.exists(), "text file unlinked");
        assert!(
            server.storage().get_node(&scope, &id).await.is_err(),
            "text node closed (absent at HEAD)"
        );
    }

    /// L2 (reversed): `move_file` LSP-gates ONLY the DESTINATION (it mints a
    /// code-kind node, like `create`). A relocate to a CODE dest whose language has
    /// no configured LSP (`b.py` → `python`) refuses (`LspUnavailable`) AFTER the
    /// trust gates and BEFORE any coordinator/disk op — SOURCE left in place, dest
    /// never created.
    #[tokio::test]
    async fn tools_gdd_move_file_destination_missing_code_lsp_refuses_source_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("a.go");
        let to = dir.path().join("b.py");
        let from_str = "a.go".to_string();
        let to_str = "b.py".to_string();

        let artifact = artifact();
        let server = empty_server(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;
        // A real graphed-and-on-disk source in a REGISTERED language (`go`).
        create(&server, &artifact, &from_str, SRC).await;

        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::MoveFile {
                    from: from_str.clone(),
                    to: to_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect_err("move to a code dest with no configured LSP must refuse");
        assert!(
            matches!(
                err,
                GddToolError::Scope(McpError::LspUnavailable { ref language, .. }) if language == "python"
            ),
            "{err:?}"
        );
        assert!(from.exists(), "source not relocated");
        assert!(!to.exists(), "missing-lsp destination never created");
    }

    /// `create_file` lands the new bytes on disk AND mints a whole-file graph
    /// node (kind classified from the path) in the same call — opened at the
    /// mid-session WORKING band `working(head_band, 1)` (DL-9/DL-11), so it is
    /// VISIBLE at HEAD yet is NOT a committed mint.
    #[tokio::test]
    async fn tools_gdd_create_file_lands_bytes_and_mints_a_file_node() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = "new.go".to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let server = empty_server(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;

        let out = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: path_str.clone(),
                    content: SRC.to_string(),
                },
            ))
            .await
            .expect("create leg");

        assert_eq!(std::fs::read_to_string(&path).unwrap(), SRC, "bytes landed");

        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        assert_eq!(out.node_id, id.to_string());
        let minted = server
            .storage()
            .get_node(&scope, &id)
            .await
            .expect("minted node");
        assert_eq!(minted.core.kind.as_str(), "file.Source");
        assert_eq!(minted.core.name.as_str(), "new.go");
        assert_eq!(
            minted.core.locator.as_ref().unwrap().file_path.as_str(),
            path_str,
            "the minted file node points at the created file"
        );
        // No artifact row exists → head_band 0, CLAMPED to band 1 (DL-70 r6) →
        // the create opens at the mid-session WORKING band `working(1, 1)`, NOT
        // a committed mint (DL-9/DL-11) and NOT band-0 legacy-committed content.
        assert_eq!(
            minted.version.version_start,
            Snapshot::working(1, 1).unwrap(),
            "fresh-corpus create opens at working(1, 1)"
        );
        assert!(
            minted.version.version_start.is_working(),
            "the create is a WORKING-band snapshot, never a committed mint"
        );
        assert!(minted.version.is_open(), "the created node is open at HEAD");
    }

    /// `create_file` is scope-gated on the minted kind BEFORE any write: a
    /// denied kind rejects `out-of-scope-write` and the file is never created.
    #[tokio::test]
    async fn tools_gdd_create_file_rejects_an_out_of_scope_kind_and_touches_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = "new.go".to_string();

        let artifact = artifact();
        let mut binding = ScopeBinding::unrestricted();
        binding.kinds_deny = std::collections::HashSet::from([String::from("file.Source")]);
        let server = empty_server(binding).await;
        record_root(&server, &artifact, dir.path()).await;

        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: path_str,
                    content: SRC.to_string(),
                },
            ))
            .await
            .expect_err("out-of-scope create must reject");

        assert!(
            matches!(err, GddToolError::Scope(McpError::OutOfScopeWrite { .. })),
            "{err}"
        );
        assert!(!path.exists(), "no file was created");
    }

    /// A server whose artifact HEAD sits at `committed(1)` (an ingest ran), so
    /// `head_band == 1` — the common post-ingest state where `apply`'s V7
    /// committed-only guard TYPED-REJECTS a working-band mint. Whole-file
    /// create/move legs must route their working-band writes through
    /// `advance_working_set` (the `Open` op), never `apply`, to survive here.
    async fn server_after_ingest(binding: ScopeBinding) -> (HyllaServer, SqliteStorage) {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        publish_fixture_base(&storage, &artifact()).await;
        let server =
            HyllaServer::new(binding, Arc::new(storage.clone())).with_trust(temp_trust().await);
        (server, storage)
    }

    /// THE core fix: `create_file` AFTER an ingest (artifact head band 1) is NOT
    /// structurally rejected. The node OPENs at `working(1, 1)` — a working-band
    /// mint `apply`'s V7 guard would reject — via the `Open` op, and disk + graph
    /// stay consistent (bytes on disk, an open HEAD node pointing at them).
    #[tokio::test]
    async fn tools_gdd_create_file_after_ingest_opens_working_band_not_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = "new.go".to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (server, _storage) = server_after_ingest(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;

        let out = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: path_str.clone(),
                    content: SRC.to_string(),
                },
            ))
            .await
            .expect("create-after-ingest must NOT be structurally rejected");

        assert_eq!(std::fs::read_to_string(&path).unwrap(), SRC, "bytes landed");
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        assert_eq!(out.node_id, id.to_string());
        let minted = server
            .storage()
            .get_node(&scope, &id)
            .await
            .expect("minted node open at HEAD");
        // Opens at working(head_band=1, 1) — the working-band mint apply() rejects.
        assert_eq!(
            minted.version.version_start,
            Snapshot::working(1, 1).unwrap(),
            "create-after-ingest opens working(1, 1)"
        );
        assert!(
            minted.version.version_start.is_working() && minted.version.is_open(),
            "an OPEN working-band node, never a committed mint"
        );
        assert_eq!(
            minted.core.locator.as_ref().unwrap().file_path.as_str(),
            path_str,
            "the minted node points at the created file"
        );
    }

    /// `move_file` AFTER an ingest: the source (an ingested committed node) is
    /// relocated and the DESTINATION OPENs at `working(1, 1)` in the current
    /// committed band via the `Open` op — the whole fold (source Close + dest
    /// Open) rides `advance_working_set`, never `apply`'s committed-only path.
    #[tokio::test]
    async fn tools_gdd_move_file_after_ingest_dest_opens_working_band() {
        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("old.go");
        let to = dir.path().join("new.go");
        std::fs::write(&from, SRC).unwrap();
        let from_str = "old.go".to_string();
        let to_str = "new.go".to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let from_id = NodeIdBuilder::new(&artifact)
            .segment(from_str.as_str())
            .build();

        // Seed the source as a COMMITTED (ingested) file node at committed(1)
        // whose locator anchors SRC's real hashes (RAW_HASH), + head band 1.
        let (server, storage) = server_after_ingest(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;
        let mut seeded = node(from_id.clone(), scope.clone(), &from_str, "file.Source");
        seeded.version = SnapshotWindow::open(Snapshot::committed(1).unwrap());
        storage
            .apply(ChangeSet {
                position: fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![seeded],
                edges: Vec::new(),
            })
            .await
            .expect("seed committed source node");

        let out = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::MoveFile {
                    from: from_str,
                    to: to_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("move-after-ingest must NOT be structurally rejected");

        assert!(!from.exists(), "source unlinked");
        assert_eq!(
            std::fs::read_to_string(&to).unwrap(),
            SRC,
            "bytes relocated"
        );
        let to_id = NodeIdBuilder::new(&artifact)
            .segment(to_str.as_str())
            .build();
        assert_eq!(out.node_id, to_id.to_string());
        let dest = server
            .storage()
            .get_node(&scope, &to_id)
            .await
            .expect("destination node open at HEAD");
        assert_eq!(
            dest.version.version_start,
            Snapshot::working(1, 1).unwrap(),
            "dest opens working(1, 1) in the committed head band"
        );
        assert!(dest.version.version_start.is_working() && dest.version.is_open());
        // Source window closed — invisible at HEAD.
        assert!(
            matches!(
                server.storage().get_node(&scope, &from_id).await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "source node window closed"
        );
    }

    /// `create_file` then `edit_region` AFTER an ingest keeps the file in the
    /// WORKING band throughout: the create OPENs at `working(1, 1)`, the edit
    /// advances it IN PLACE to `working(1, 2)` — never a committed mint mid
    /// session (`hylla_gdd_commit` re-stamps the band later).
    #[tokio::test]
    async fn tools_gdd_create_then_edit_after_ingest_stays_in_working_band() {
        let dir = tempfile::tempdir().unwrap();
        let path_str = "new.go".to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (server, _storage) = server_after_ingest(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();

        create(&server, &artifact, &path_str, SRC).await; // opens working(1, 1)
        let created = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            created.version.version_start,
            Snapshot::working(1, 1).unwrap(),
            "create opens working(1, 1) after ingest"
        );

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "package main\n\nfunc a() { return }\n\nfunc b() {}\n".into(),
                },
            ))
            .await
            .expect("edit the created whole-file node");

        let edited = server.storage().get_node(&scope, &id).await.unwrap();
        assert!(
            edited.version.version_start.is_working(),
            "the file stays in the working band after the edit"
        );
        assert_eq!(
            edited.version.version_start,
            Snapshot::working(1, 2).unwrap(),
            "edit advances the created node IN PLACE to working(1, 2)"
        );
    }

    /// V7 divergence safety: a `create_file` whose graph identity ALREADY has an
    /// open row (a divergent state — an open node with no file on disk) is
    /// rejected BEFORE bage writes any bytes, so the reject leaves NO stranded
    /// disk bytes. The pre-check forecloses the F2 disk/graph divergence the old
    /// disk-first-then-`apply`-reject path created.
    #[tokio::test]
    async fn tools_gdd_create_over_open_identity_rejects_leaving_no_stranded_disk_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("live.go");
        let path_str = "live.go".to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        // A graph node is already OPEN at this identity, yet no file exists on
        // disk — the exact divergence a graph-write reject must not deepen.
        let existing = node(id.clone(), scope.clone(), &path_str, "file.Source");
        let server = server_with(existing, scope.clone(), ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;
        assert!(!path.exists(), "precondition: no file on disk");

        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: path_str.clone(),
                    content: SRC.to_string(),
                },
            ))
            .await
            .expect_err("create over an open identity must reject");
        assert!(matches!(err, GddToolError::Exists { .. }), "{err}");
        // No stranded disk bytes: the reject aborted before the disk mutation.
        assert!(!path.exists(), "no file written before the graph reject");
        // The pre-existing node is byte-intact.
        let unchanged = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(unchanged.version.version_start, Snapshot::new(1));
    }

    /// `delete_file` with a raw_hash the live bytes do NOT match is a hard
    /// drift reject: neither the file nor its graph node is touched.
    #[tokio::test]
    async fn tools_gdd_delete_file_with_stale_hash_hard_rejects_touching_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        let path_str = "main.go".to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let server = empty_server(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;
        create(&server, &artifact, &path_str, SRC).await;

        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str.clone(),
                    // A well-formed 16-hex digest the live bytes cannot hash to.
                    expected_raw_hash: "0000000000000000".into(),
                },
            ))
            .await
            .expect_err("stale-hash delete must reject");

        assert!(matches!(err, GddToolError::Drift { .. }), "{err}");
        assert!(path.exists(), "the file was NOT unlinked");
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        assert!(
            server.storage().get_node(&scope, &id).await.is_ok(),
            "the graph node is still open"
        );
    }

    /// THE G-sweep fix: `delete_file` AFTER an ingest of a node CREATED THIS
    /// SESSION (open row at `working(1, 1)`, the class `apply`'s V7 committed-only
    /// guard REJECTS) closes cleanly via the working-band `Close` fold — the file
    /// is unlinked and the node's window closes at `working(1, 2)` with no
    /// successor row. Before the fix this delete drove `apply`, which typed-
    /// rejected the working-band close AFTER the disk unlink → file gone, node
    /// left open at HEAD (F2 disk/graph divergence).
    #[tokio::test]
    async fn tools_gdd_delete_after_ingest_of_created_node_closes_via_working_band() {
        use futures::StreamExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = "new.go".to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        let (server, _storage) = server_after_ingest(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;

        create(&server, &artifact, &path_str, SRC).await; // opens working(1, 1)
        assert_eq!(
            server
                .storage()
                .get_node(&scope, &id)
                .await
                .unwrap()
                .version
                .version_start,
            Snapshot::working(1, 1).unwrap(),
            "created-after-ingest node opens working(1, 1)"
        );

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("delete of a created-this-session working-band node must close cleanly");

        assert!(!path.exists(), "file unlinked on graph success");
        assert!(
            matches!(
                server.storage().get_node(&scope, &id).await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "node gone at HEAD"
        );
        // Closed at working(1, 2) — resolvable at its create as_of working(1, 1).
        let at: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(Snapshot::working(1, 1).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        let closed = at
            .iter()
            .find(|n| n.core.id == id)
            .expect("deleted created node still resolvable at its create as_of");
        assert_eq!(
            closed.version.version_end,
            Some(Snapshot::working(1, 2).unwrap()),
            "window closed at working(1, 2), no successor row (DL-11)"
        );
    }

    /// The falsifier's create→edit→delete-after-ingest e2e: EVERY leg stays in
    /// the WORKING band and NONE is rejected by `apply`'s V7 committed-only guard.
    /// create opens `working(1, 1)`; edit advances it IN PLACE to `working(1, 2)`;
    /// delete closes that working row at `working(1, 3)` (file unlinked). The
    /// whole chain lives in the working band until `hylla_gdd_commit` re-stamps it.
    #[tokio::test]
    async fn tools_gdd_create_edit_delete_after_ingest_all_working_band() {
        use futures::StreamExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = "new.go".to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        let (server, _storage) = server_after_ingest(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;

        create(&server, &artifact, &path_str, SRC).await; // working(1, 1)
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "package main\n\nfunc a() { return }\n\nfunc b() {}\n".into(),
                },
            ))
            .await
            .expect("edit the created node after ingest, working band");

        let edited = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            edited.version.version_start,
            Snapshot::working(1, 2).unwrap(),
            "edit advances the created node IN PLACE to working(1, 2)"
        );
        // Delete drift-gates on the CURRENT live hash the edit rewrote.
        let raw = edited
            .core
            .locator
            .as_ref()
            .unwrap()
            .file_raw_hash
            .as_str()
            .to_string();

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str.clone(),
                    expected_raw_hash: raw,
                },
            ))
            .await
            .expect("delete after edit, working band, NO apply-guard reject");

        assert!(!path.exists(), "file unlinked");
        assert!(
            matches!(
                server.storage().get_node(&scope, &id).await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "node gone at HEAD after the working-band delete"
        );
        // Closed at working(1, 3), resolvable at its post-edit as_of working(1, 2).
        let at: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(Snapshot::working(1, 2).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        let closed = at
            .iter()
            .find(|n| n.core.id == id)
            .expect("deleted node resolvable at its post-edit as_of");
        assert_eq!(
            closed.version.version_end,
            Some(Snapshot::working(1, 3).unwrap()),
            "edited-then-deleted node closes at working(1, 3)"
        );
    }

    /// Full mid-session lifecycle AFTER an ingest — create→edit→delete then a
    /// fresh create→move — every leg a WORKING-band write through the primitive,
    /// none rejected by `apply`'s V7 guard. Proves the whole GDD file-op surface
    /// (not just delete) is guard-safe once the artifact has committed history.
    #[tokio::test]
    async fn tools_gdd_full_session_create_edit_delete_move_after_ingest_no_apply_reject() {
        let dir = tempfile::tempdir().unwrap();
        let f1 = dir.path().join("f1.go");
        let f2 = dir.path().join("f2.go");
        let f3 = dir.path().join("f3.go");
        let f1_str = "f1.go".to_string();
        let f2_str = "f2.go".to_string();
        let f3_str = "f3.go".to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (server, _storage) = server_after_ingest(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;

        let f1_id = NodeIdBuilder::new(&artifact)
            .segment(f1_str.as_str())
            .build();
        let f3_id = NodeIdBuilder::new(&artifact)
            .segment(f3_str.as_str())
            .build();

        // create f1 → working(1, 1); edit f1 → working(1, 2); delete f1.
        create(&server, &artifact, &f1_str, SRC).await;
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: f1_id.to_string(),
                    new_text: "package main\n\nfunc a() { return }\n\nfunc b() {}\n".into(),
                },
            ))
            .await
            .expect("edit f1");
        let raw_f1 = server
            .storage()
            .get_node(&scope, &f1_id)
            .await
            .unwrap()
            .core
            .locator
            .unwrap()
            .file_raw_hash
            .as_str()
            .to_string();
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: f1_str.clone(),
                    expected_raw_hash: raw_f1,
                },
            ))
            .await
            .expect("delete f1 (working band)");
        assert!(!f1.exists());
        assert!(matches!(
            server.storage().get_node(&scope, &f1_id).await,
            Err(StorageError::NodeNotFound { .. })
        ));

        // create f2 → working(1, 1); move f2 → f3 (dest opens working(1, 2)).
        create(&server, &artifact, &f2_str, SRC).await;
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::MoveFile {
                    from: f2_str.clone(),
                    to: f3_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("move f2 → f3 (working band)");

        assert!(!f2.exists(), "move source unlinked");
        assert_eq!(
            std::fs::read_to_string(&f3).unwrap(),
            SRC,
            "bytes relocated"
        );
        let dest = server.storage().get_node(&scope, &f3_id).await.unwrap();
        assert_eq!(
            dest.version.version_start,
            Snapshot::working(1, 2).unwrap(),
            "move destination opens working(1, 2) in the committed head band"
        );
        assert!(dest.version.version_start.is_working() && dest.version.is_open());
    }

    /// Divergence invariant under a delete racing a same-file edit: whatever the
    /// outcome, the file's on-disk presence EQUALS the node's open-at-HEAD state —
    /// never a stranded unlink with an orphaned open node, and never a closed node
    /// with the bytes still on disk. Delete takes the artifact's EXCLUSIVE GDD
    /// guard while edit takes the SHARED side, so their whole dual-write legs are
    /// linearly ordered. Edit-first means delete sees drift and leaves file+node
    /// present/open; delete-first means edit reads only after close+unlink and
    /// rejects. The assertion is therefore race-outcome-independent.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn tools_gdd_delete_racing_edit_never_diverges() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        let path_str = "main.go".to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        let server = empty_server(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;

        create(&server, &artifact, &path_str, SRC).await; // node open working(0, 1)

        let del = {
            let server = server.clone();
            let artifact = artifact.clone();
            let path_str = path_str.clone();
            tokio::spawn(async move {
                server
                    .run_graph_edit(params(
                        &artifact,
                        GraphEditLeg::DeleteFile {
                            path: path_str,
                            expected_raw_hash: RAW_HASH.to_string(),
                        },
                    ))
                    .await
            })
        };
        let edt = {
            let server = server.clone();
            let artifact = artifact.clone();
            let id = id.clone();
            tokio::spawn(async move {
                server
                    .run_graph_edit(params(
                        &artifact,
                        GraphEditLeg::EditRegion {
                            node_id: id.to_string(),
                            new_text: "package main\n\nfunc a() { _ = 1 }\n\nfunc b() {}\n".into(),
                        },
                    ))
                    .await
            })
        };
        let (d, e) = tokio::join!(del, edt);
        let d = d.expect("delete task joins");
        let e = e.expect("edit task joins");
        let wins = [d.is_ok(), e.is_ok()].into_iter().filter(|ok| *ok).count();
        assert_eq!(
            wins, 1,
            "exclusive delete vs shared edit has exactly one successful leg: delete={d:?} edit={e:?}"
        );
        let loser = d
            .as_ref()
            .err()
            .or_else(|| e.as_ref().err())
            .expect("exactly one leg loses");
        assert!(
            matches!(
                loser,
                GddToolError::Drift { .. }
                    | GddToolError::Storage(StorageError::NodeNotFound { .. })
            ),
            "loser is the expected linearized drift/not-found reject, got {loser}"
        );

        // The anti-divergence invariant: bytes-present iff node-open. No stranded
        // state on either the winning or the rejected path.
        let file_present = path.exists();
        let node_open = server.storage().get_node(&scope, &id).await.is_ok();
        assert_eq!(
            file_present, node_open,
            "delete/edit race left divergence: file_present={file_present} node_open={node_open}"
        );
    }

    /// The dispatch-level lock contract is deterministic, not merely inferred
    /// from a scheduler-dependent race: while an ordinary same-artifact edit guard
    /// is held, delete cannot enter its graph/disk body. Releasing the shared guard
    /// lets the queued delete close+unlink normally.
    #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
    async fn tools_gdd_delete_waits_for_same_artifact_shared_guard() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        let path_str = "main.go".to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        let server = empty_server(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;

        create(&server, &artifact, &path_str, SRC).await;
        let held_shared = server.gdd_edit_guard(&artifact).await;
        let started = Arc::new(tokio::sync::Barrier::new(2));
        let mut delete = {
            let server = server.clone();
            let artifact = artifact.clone();
            let path_str = path_str.clone();
            let started = started.clone();
            tokio::spawn(async move {
                started.wait().await;
                server
                    .run_graph_edit(params(
                        &artifact,
                        GraphEditLeg::DeleteFile {
                            path: path_str,
                            expected_raw_hash: RAW_HASH.to_string(),
                        },
                    ))
                    .await
            })
        };
        started.wait().await;

        assert!(
            tokio::time::timeout(std::time::Duration::from_millis(25), &mut delete)
                .await
                .is_err(),
            "delete must remain queued behind the held same-artifact shared guard"
        );
        assert!(path.exists(), "queued delete has not touched disk");
        assert!(
            server.storage().get_node(&scope, &id).await.is_ok(),
            "queued delete has not closed the graph node"
        );

        drop(held_shared);
        delete
            .await
            .expect("delete task joins")
            .expect("delete succeeds after shared guard releases");
        assert!(!path.exists(), "released delete unlinks the file");
        assert!(matches!(
            server.storage().get_node(&scope, &id).await,
            Err(StorageError::NodeNotFound { .. })
        ));
    }

    /// `delete_file` with the matching raw_hash unlinks the file AND closes its
    /// graph node's version window at a WORKING snapshot with NO successor row
    /// (DL-11): the deletion is VISIBLE at HEAD (no open HEAD row survives) yet
    /// the node stays readable at the prior COMMITTED `as_of` it was ingested
    /// at — a mid-session working deletion, NEVER a committed mint.
    ///
    /// Seeds a COMMITTED (ingested) node at `committed(1)` — bytes on disk hash
    /// to [`RAW_HASH`], the drift gate's expected value — so the close is
    /// forward off a real committed row, the case the working-band ruling
    /// targets (a created-then-deleted working node never had a committed span).
    #[tokio::test]
    async fn tools_gdd_delete_file_unlinks_and_closes_the_node_window() {
        use futures::StreamExt as _;
        use hylla_storage::ArtifactMeta;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = "main.go".to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();

        // Seed as a committed(1) ingested node + artifact HEAD at committed(1),
        // so head_band == 1 and the delete closes forward at working(1, 1).
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        publish_fixture_base(&storage, &artifact).await;
        let mut seeded = node(id.clone(), scope.clone(), &path_str, "file.Source");
        seeded.version = SnapshotWindow::open(Snapshot::committed(1).unwrap());
        storage
            .apply(ChangeSet {
                position: fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![seeded],
                edges: Vec::new(),
            })
            .await
            .expect("seed committed node");
        storage
            .upsert_artifact(
                &artifact,
                &ArtifactMeta {
                    display_name: "fixture".into(),
                    latest_version: Snapshot::committed(1).unwrap(),
                    split_label: None,
                    structural_only: false,
                },
            )
            .await
            .expect("artifact HEAD at committed(1)");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(temp_trust().await);
        record_root(&server, &artifact, dir.path()).await;

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("delete leg");

        assert!(!path.exists(), "the file was unlinked");
        // Gone at HEAD: the closed working window leaves no open HEAD row.
        assert!(
            matches!(
                server.storage().get_node(&scope, &id).await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "the file node's window is closed — no open HEAD row (DL-11)"
        );
        // Still present at the prior committed as_of: the window closed at
        // working(1, 1) so it still CONTAINS committed(1).
        let as_of: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(Snapshot::committed(1).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        let historical = as_of
            .iter()
            .find(|n| n.core.id == id)
            .expect("deleted node still visible at prior committed as_of");
        assert_eq!(
            historical.version.version_start,
            Snapshot::committed(1).unwrap()
        );
        assert_eq!(
            historical.version.version_end,
            Some(Snapshot::working(1, 1).unwrap()),
            "window closed at the WORKING band with no successor row (DL-11)"
        );
    }

    /// `move_file` relocates the bytes unchanged AND reflects the move in the
    /// graph in the same call: the source node's window CLOSES at a WORKING
    /// snapshot and a fresh whole-file node OPENS at the destination at that
    /// SAME working snapshot (DL-9) — a mid-session relocate, never a committed
    /// mint. Source created at `working(1, 1)`, so the move lands at
    /// `working(1, 2)`.
    #[tokio::test]
    async fn tools_gdd_move_file_relocates_bytes_and_reflects_in_graph() {
        use futures::StreamExt as _;

        let dir = tempfile::tempdir().unwrap();
        let from = dir.path().join("old.go");
        let to = dir.path().join("new.go");
        let from_str = "old.go".to_string();
        let to_str = "new.go".to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let server = empty_server(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;
        create(&server, &artifact, &from_str, SRC).await;

        let from_id = NodeIdBuilder::new(&artifact)
            .segment(from_str.as_str())
            .build();
        let raw = server
            .storage()
            .get_node(&scope, &from_id)
            .await
            .unwrap()
            .core
            .locator
            .unwrap()
            .file_raw_hash
            .as_str()
            .to_string();

        let out = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::MoveFile {
                    from: from_str,
                    to: to_str.clone(),
                    expected_raw_hash: raw,
                },
            ))
            .await
            .expect("move leg");

        assert!(!from.exists(), "source unlinked");
        assert_eq!(
            std::fs::read_to_string(&to).unwrap(),
            SRC,
            "bytes relocated"
        );

        let to_id = NodeIdBuilder::new(&artifact)
            .segment(to_str.as_str())
            .build();
        assert_eq!(out.node_id, to_id.to_string());
        assert!(
            matches!(
                server.storage().get_node(&scope, &from_id).await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "source node window closed — no open HEAD row"
        );
        let dest = server
            .storage()
            .get_node(&scope, &to_id)
            .await
            .expect("destination node opened");
        assert_eq!(dest.core.locator.unwrap().file_path.as_str(), to_str);
        // Old id CLOSED working, new id OPEN working — one shared working
        // snapshot working(1, 2) (source created at working(1, 1)), never a
        // committed mint (DL-9).
        assert_eq!(
            dest.version.version_start,
            Snapshot::working(1, 2).unwrap(),
            "destination opens at the shared working snapshot"
        );
        assert!(
            dest.version.version_start.is_working() && dest.version.is_open(),
            "destination is an OPEN working-band node"
        );
        // The source's closed window still resolves at its working as_of, ending
        // exactly at the shared move snapshot.
        let as_of: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(Snapshot::working(1, 1).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        let closed_src = as_of
            .iter()
            .find(|n| n.core.id == from_id)
            .expect("source visible at its working as_of");
        assert_eq!(
            closed_src.version.version_end,
            Some(Snapshot::working(1, 2).unwrap()),
            "source closed at the shared working snapshot"
        );
    }

    /// Committed-HEAD-axis invariant (V2b-2, supersedes the G3-R3 "past the
    /// artifact HEAD" mint): `edit_region` never consults the committed ARTIFACT
    /// HEAD. The new working snapshot's band comes from the EDITED ROW's own band
    /// (clamped `>= 1`, DL-71 `derive_new_snapshot`), NOT the artifact head — so a
    /// committed row seeded at `working(0, 10)` (a legacy band-0 committed value,
    /// seq irrelevant) first-edits to `working(1, 1)`, band 1, regardless of the
    /// committed HEAD sitting at `committed(11)` on the orthogonal band axis. The
    /// old forward-only-past-HEAD mint is dead: working seqs live BELOW committed
    /// band+1 by construction, so a later ingest run's `as_of` is never leaked
    /// into.
    #[tokio::test]
    async fn tools_gdd_edit_region_advances_working_band_ignoring_committed_head() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        // Committed row seeded at working(0, 10) (legacy band-0 committed value 10
        // — `apply` accepts it; the single-source predicate reads it as committed).
        // A later committed HEAD sits at committed(11) on the ORTHOGONAL band axis
        // — it must NOT be consulted for the working successor's band.
        let mut n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        n.version = SnapshotWindow::open(Snapshot::working(0, 10).unwrap());
        let server = server_with_base_at(
            n,
            scope.clone(),
            ScopeBinding::unrestricted(),
            hylla_storage::IngestGit::Gitless,
            Snapshot::committed(11).unwrap(),
        )
        .await;

        server
            .run_graph_edit(GraphEditParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                leg: GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            })
            .await
            .expect("edit lands");

        let updated = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            updated.version.version_start,
            Snapshot::working(1, 1).unwrap(),
            "first-edit successor in the row's OWN band (0 -> clamp 1), committed HEAD ignored"
        );
    }

    /// G3-R1 + G3-R2 regression at the TOOL level, on a REAL nested-decl
    /// fixture (Rust impl containing a method, locators minted by the same
    /// `hylla-ingest` parser ingest uses):
    ///
    /// 1. editing the INNER method must succeed (the enclosing impl node used
    ///    to hard-reject the fold is gone) and recompute the ENCLOSING node's
    ///    `region_hash`, so
    /// 2. a SECOND `edit_region` on the ENCLOSING impl node resolves `Exact`
    ///    and lands (used to `RegionConflict`), with its CONTAINED method
    ///    node RE-INGESTED (not `AmbiguousOverlap`-rejected) and every file
    ///    node's `file_raw_hash` consistent with the live bytes.
    #[tokio::test]
    async fn tools_gdd_edit_region_handles_enclosing_and_contained_nested_decls() {
        const RS_SRC: &str =
            "struct S;\n\nimpl S {\n    fn m(&self) -> i32 {\n        1\n    }\n}\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lib.rs");
        std::fs::write(&path, RS_SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        // Mint nodes from the SAME parse ingest would produce — real bage
        // blocks with real locators, not hand-typed hashes.
        let parsed = hylla_ingest::FileParser::new()
            .parse_file(camino::Utf8Path::new(&path_str))
            .expect("parse fixture");
        let impl_block = parsed
            .blocks
            .iter()
            .find(|b| b.kind == "impl_item")
            .expect("impl block");
        let m_block = parsed
            .blocks
            .iter()
            .find(|b| b.kind == "function_item")
            .expect("method block");

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let impl_id = NodeIdBuilder::new(&artifact).segment("lib.rs/impl").build();
        let m_id = NodeIdBuilder::new(&artifact).segment("lib.rs/m").build();
        let mk = |id: &NodeId, block: &hylla_ingest::ParsedBlock| ModelNode {
            core: NodeCore {
                id: id.clone(),
                scope: scope.clone(),
                kind: format!("code.{}", block.kind).into(),
                name: if block.name.is_empty() {
                    "anonymous".into()
                } else {
                    block.name.as_str().into()
                },
                locator: Some(block.locator.clone()),
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            axes: fixture_axes(),
            enrichment: None,
        };

        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        publish_fixture_base(&storage, &self::artifact()).await;
        storage
            .apply(ChangeSet {
                position: fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![mk(&impl_id, impl_block), mk(&m_id, m_block)],
                edges: Vec::new(),
            })
            .await
            .expect("seed impl + method nodes");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(temp_trust().await);

        let edit = |node_id: String, new_text: &str| {
            server.run_graph_edit(GraphEditParams {
                artifact_id: artifact.artifact_id.to_string(),
                branch: artifact.branch.to_string(),
                leg: GraphEditLeg::EditRegion {
                    node_id,
                    new_text: new_text.into(),
                },
            })
        };

        // (1) Inner edit: the enclosing impl node no longer breaks the fold.
        edit(m_id.to_string(), "fn m(&self) -> i32 {\n        2\n    }")
            .await
            .expect("inner edit folds with an enclosing ancestor present");

        // (2) THE regression: editing the ENCLOSING impl now resolves Exact
        // (recomputed hash), and its CONTAINED method is re-ingested.
        edit(
            impl_id.to_string(),
            "impl S {\n    fn m(&self) -> i32 {\n        3\n    }\n}",
        )
        .await
        .expect("enclosing edit resolves Exact; contained child re-ingested");

        // Contained method node was REFRESHED against the live bytes...
        let live = std::fs::read_to_string(&path).unwrap();
        assert!(live.contains("        3"), "{live}");
        let reparsed = hylla_ingest::FileParser::new()
            .parse_file(camino::Utf8Path::new(&path_str))
            .expect("re-parse live file");
        let m_after = server.storage().get_node(&scope, &m_id).await.unwrap();
        let m_loc = m_after.core.locator.unwrap();
        let live_m = reparsed
            .blocks
            .iter()
            .find(|b| b.kind == "function_item")
            .unwrap();
        assert_eq!(m_loc.start_byte, live_m.locator.start_byte, "live span");
        assert_eq!(m_loc.region_hash, live_m.locator.region_hash, "live hash");

        // ...and file_raw_hash is consistent across ALL file nodes post-edit.
        let impl_after = server.storage().get_node(&scope, &impl_id).await.unwrap();
        let impl_loc = impl_after.core.locator.unwrap();
        assert_eq!(impl_loc.file_raw_hash, reparsed.file_raw_hash);
        assert_eq!(m_loc.file_raw_hash, reparsed.file_raw_hash);
        assert_eq!(
            impl_after.version.version_start, m_after.version.version_start,
            "one atomic intersection batch"
        );
    }

    /// DL-5(c) at the tool level: THREE sequential `edit_region` calls on the
    /// SAME region. The seeded committed row (band 0) close+mints its working
    /// successor working(1,1) on the FIRST edit (DL-71 first-edit leg), then the
    /// two later edits advance that OPEN working row IN PLACE working(1,1)→(1,2)→
    /// (1,3). The open-row count stays 1 throughout; the later edits mint NO
    /// history — an `as_of` read at each in-place-passed working seq ((1,1),(1,2))
    /// finds the node ABSENT, proving those advances never closed+inserted.
    #[tokio::test]
    async fn tools_gdd_three_sequential_edits_advance_in_place_row_count_one() {
        use futures::StreamExt as _;

        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        // Seeded committed (band-0 `Snapshot::new(1)`); `apply` rejects a true
        // working seed, so the row starts committed and the first edit close+mints
        // its working successor working(1, 1) (DL-71 first-edit leg).
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;

        for (i, text) in [
            "func a() { return 1 }",
            "func a() { return 2 }",
            "func a() { return 3 }",
        ]
        .into_iter()
        .enumerate()
        {
            server
                .run_graph_edit(params(
                    &artifact,
                    GraphEditLeg::EditRegion {
                        node_id: id.to_string(),
                        new_text: text.into(),
                    },
                ))
                .await
                .expect("edit lands");

            let updated = server.storage().get_node(&scope, &id).await.unwrap();
            // Edit 0 (i=0) first-edits committed -> working(1,1); edits 1,2 advance
            // that working row in place -> working(1,2), working(1,3).
            assert_eq!(
                updated.version.version_start,
                Snapshot::working(1, i as i64 + 1).unwrap(),
                "first edit close+mints working(1,1); later edits advance in place"
            );
            // Exactly ONE open row for the file — no per-edit history growth.
            let open: Vec<Node> = server
                .storage()
                .nodes(NodeQuery {
                    scope: Some(scope.clone()),
                    file_path: Some(Utf8PathBuf::from(path_str.clone())),
                    ..Default::default()
                })
                .map(|r| r.expect("row"))
                .collect()
                .await;
            assert_eq!(open.len(), 1, "row count stays 1 across edits");
        }

        // Each working seq the OPEN row passed THROUGH in place ((1,1),(1,2) — it
        // now sits at (1,3)) left NO persisted row: had an in-place edit instead
        // done a close+insert, an `as_of` at that seq would resolve the node.
        for seq in 1..=2 {
            let at: Vec<Node> = server
                .storage()
                .nodes(NodeQuery {
                    scope: Some(scope.clone()),
                    snapshot: Some(SnapshotPredicate::at(Snapshot::working(1, seq).unwrap())),
                    ..Default::default()
                })
                .map(|r| r.expect("row"))
                .collect()
                .await;
            assert!(
                at.iter().all(|node| node.core.id != id),
                "no history row persisted at working(1, {seq}) — in-place UPDATE"
            );
        }
    }

    /// A file of FIVE committed sibling decls edited 3× keeps each sibling at ONE
    /// open row — the "one open row per identity" invariant is band-wide, not just
    /// the edited node (DL-5(c)). Editing `a` shifts `b`..`e` each time; on the
    /// FIRST edit every sibling first-edits its committed row to working(1,1)
    /// (DL-71), then the two later edits advance each in place, so after three
    /// edits every node sits at a single open working row at working(1, 3), five
    /// open rows total.
    #[tokio::test]
    async fn tools_gdd_editing_one_of_five_siblings_thrice_keeps_each_at_one_row() {
        use futures::StreamExt as _;

        const SRC5: &str = "package main\n\nfunc a() {}\n\nfunc b() {}\n\nfunc c() {}\n\nfunc d() {}\n\nfunc e() {}\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC5).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        // Mint one node per parsed function decl — real bage blocks/locators.
        let parsed = hylla_ingest::FileParser::new()
            .parse_file(camino::Utf8Path::new(&path_str))
            .expect("parse fixture");
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let funcs: Vec<(NodeId, &hylla_ingest::ParsedBlock)> = parsed
            .blocks
            .iter()
            .filter(|b| b.kind == "function_declaration")
            .map(|b| {
                (
                    NodeIdBuilder::new(&artifact)
                        .segment(format!("main.go/{}", b.name))
                        .build(),
                    b,
                )
            })
            .collect();
        assert_eq!(funcs.len(), 5, "five sibling decls seeded");
        let a_id = funcs
            .iter()
            .find(|(_, b)| b.name == "a")
            .map(|(id, _)| id.clone())
            .expect("func a");

        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        publish_fixture_base(&storage, &artifact).await;
        let seed: Vec<ModelNode> = funcs
            .iter()
            .map(|(id, b)| ModelNode {
                core: NodeCore {
                    id: id.clone(),
                    scope: scope.clone(),
                    kind: format!("code.{}", b.kind).into(),
                    name: b.name.as_str().into(),
                    locator: Some(b.locator.clone()),
                    content: None,
                    veracity: None,
                    embedding_rejected: false,
                    external_calls: Vec::new(),
                    split_label: None,
                    structural_only: false,
                },
                // Committed seed (band-0 legacy value 1 == `Snapshot::new(1)`);
                // `apply` accepts it, and the first edit close+mints working(1,1).
                version: SnapshotWindow::open(Snapshot::working(0, 1).unwrap()),
                axes: fixture_axes(),
                enrichment: None,
            })
            .collect();
        storage
            .apply(ChangeSet {
                position: fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: seed,
                edges: Vec::new(),
            })
            .await
            .expect("seed five siblings");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(temp_trust().await);

        for text in ["func a() { return 1 }", "func a() { _ = 2 }", "func a() {}"] {
            server
                .run_graph_edit(params(
                    &artifact,
                    GraphEditLeg::EditRegion {
                        node_id: a_id.to_string(),
                        new_text: text.into(),
                    },
                ))
                .await
                .expect("edit lands");
        }

        // Every sibling ends at a SINGLE open working row at working(1, 3) (a
        // first-edit to working(1,1) + two in-place advances); five open rows total.
        let open: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                file_path: Some(Utf8PathBuf::from(path_str.clone())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        assert_eq!(
            open.len(),
            5,
            "one open row per sibling — no history growth"
        );
        for (id, _) in &funcs {
            let n = server.storage().get_node(&scope, id).await.unwrap();
            assert_eq!(
                n.version.version_start,
                Snapshot::working(1, 3).unwrap(),
                "sibling {id} first-edited then advanced in place to working(1, 3)"
            );
        }
    }

    /// Edit + contained-child delete in ONE intersection fold, applied
    /// ATOMICALLY (DL-11): emptying `impl S {}` deletes method `m`, so `m`'s
    /// window CLOSES at the working band (invisible at HEAD, still resolvable at
    /// its prior `as_of`) while the enclosing `impl` advances IN PLACE — both in
    /// one `advance_working_set` transaction, so either both land or neither.
    #[tokio::test]
    async fn tools_gdd_edit_deleting_a_child_closes_it_at_working_atomically() {
        use futures::StreamExt as _;

        const RS_SRC: &str =
            "struct S;\n\nimpl S {\n    fn m(&self) -> i32 {\n        1\n    }\n}\n";
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("lib.rs");
        std::fs::write(&path, RS_SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let parsed = hylla_ingest::FileParser::new()
            .parse_file(camino::Utf8Path::new(&path_str))
            .expect("parse fixture");
        let impl_block = parsed
            .blocks
            .iter()
            .find(|b| b.kind == "impl_item")
            .expect("impl block");
        let m_block = parsed
            .blocks
            .iter()
            .find(|b| b.kind == "function_item")
            .expect("method block");

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let impl_id = NodeIdBuilder::new(&artifact).segment("lib.rs/impl").build();
        let m_id = NodeIdBuilder::new(&artifact).segment("lib.rs/m").build();
        let mk = |id: &NodeId, block: &hylla_ingest::ParsedBlock| ModelNode {
            core: NodeCore {
                id: id.clone(),
                scope: scope.clone(),
                kind: format!("code.{}", block.kind).into(),
                name: block.name.as_str().into(),
                locator: Some(block.locator.clone()),
                content: None,
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            // Committed seed (band-0 legacy value 1 == `Snapshot::new(1)`); `apply`
            // accepts it. The fold first-edits the impl to working(1,1) and closes
            // the deleted child at that same working snapshot.
            version: SnapshotWindow::open(Snapshot::working(0, 1).unwrap()),
            axes: fixture_axes(),
            enrichment: None,
        };
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        publish_fixture_base(&storage, &self::artifact()).await;
        storage
            .apply(ChangeSet {
                position: fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![mk(&impl_id, impl_block), mk(&m_id, m_block)],
                edges: Vec::new(),
            })
            .await
            .expect("seed impl + method");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(temp_trust().await);

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: impl_id.to_string(),
                    new_text: "impl S {}".into(),
                },
            ))
            .await
            .expect("edit+delete fold lands");

        // The enclosing impl first-edited its committed row (open, working(1, 1)).
        let impl_after = server.storage().get_node(&scope, &impl_id).await.unwrap();
        assert_eq!(
            impl_after.version.version_start,
            Snapshot::working(1, 1).unwrap(),
            "impl first-edited to the working band"
        );

        // The contained method is CLOSED — invisible at HEAD (no open row).
        assert!(
            matches!(
                server.storage().get_node(&scope, &m_id).await,
                Err(StorageError::NodeNotFound { .. })
            ),
            "deleted child has no open HEAD row"
        );

        // ...yet still resolvable at its pre-edit working `as_of`, its window
        // closed exactly at the working snapshot the fold advanced to (DL-11).
        let as_of: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                snapshot: Some(SnapshotPredicate::at(Snapshot::working(0, 1).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        let closed_m = as_of
            .iter()
            .find(|n| n.core.id == m_id)
            .expect("deleted child visible at prior working as_of");
        assert_eq!(
            closed_m.version.version_end,
            Some(Snapshot::working(1, 1).unwrap()),
            "child window closed at the working band, no successor row (DL-11)"
        );
    }

    /// The V2b-F1 core invariant: no working `as_of` in band 0 resolves more
    /// than ONE row for `id` under `path`. Scans every working seq `1..=max_seq`
    /// and counts the identity's rows a time-travel read surfaces — the direct
    /// encoding of "no two overlapping windows".
    async fn assert_no_overlap_for(
        server: &HyllaServer,
        scope: &Scope,
        id: &NodeId,
        path: &str,
        max_seq: i64,
    ) {
        for seq in 1..=max_seq {
            let rows: Vec<Node> = server
                .storage()
                .nodes(NodeQuery {
                    scope: Some(scope.clone()),
                    file_path: Some(Utf8PathBuf::from(path)),
                    snapshot: Some(SnapshotPredicate::at(Snapshot::working(0, seq).unwrap())),
                    ..Default::default()
                })
                .map(|r| r.expect("row"))
                .collect()
                .await;
            let n = rows.iter().filter(|n| &n.core.id == id).count();
            assert!(
                n <= 1,
                "V2b-F1: {n} rows of {id} resolvable at one working as_of working(0, {seq})"
            );
        }
    }

    /// V2b-F1 overlap case: a legal create→edit→delete→create on ONE path never
    /// leaves two rows resolvable at a single working `as_of`. The edit bumps
    /// the working seq (working(0,1)→working(0,2)) so the delete closes ABOVE
    /// the create (at working(0,3)); the recreate consults that CLOSED delete
    /// row — not just the absent OPEN row `apply()`'s upsert guard sees — and
    /// opens strictly above it at working(0,4). BEFORE the fix the recreate
    /// minted a fixed working(0,1), whose open window straddled the closed
    /// [w2,w3) delete row → two rows at as_of working(0,2).
    #[tokio::test]
    async fn tools_gdd_create_edit_delete_recreate_never_overlaps_windows() {
        let dir = tempfile::tempdir().unwrap();
        let path_str = "main.go".to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        let server = empty_server(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;

        create(&server, &artifact, &path_str, SRC).await; // opens working(1, 1)
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "package main\n\nfunc a() { return }\n\nfunc b() {}\n".into(),
                },
            ))
            .await
            .expect("edit leg"); // advances IN PLACE to working(1, 2)

        // The delete drift gate needs the CURRENT live raw hash — read it off
        // the node's own locator, which the edit rewrote to the new file hash.
        let after_edit = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            after_edit.version.version_start,
            Snapshot::working(1, 2).unwrap(),
            "edit advanced the working seq in place"
        );
        let raw = after_edit
            .core
            .locator
            .as_ref()
            .unwrap()
            .file_raw_hash
            .as_str()
            .to_string();

        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str.clone(),
                    expected_raw_hash: raw,
                },
            ))
            .await
            .expect("delete leg"); // closes working(1,2) at working(1, 3)

        create(&server, &artifact, &path_str, SRC).await; // reopens above closed

        let reopened = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            reopened.version.version_start,
            Snapshot::working(1, 4).unwrap(),
            "recreate opens strictly above the closed delete row (working(1,3))"
        );
        assert_no_overlap_for(&server, &scope, &id, &path_str, 5).await;
    }

    /// V2b-F1 resurrection case: create→delete→create at an IDENTICAL path does
    /// NOT flip the closed delete row back open through the
    /// `ON CONFLICT(...,version_start) DO UPDATE` upsert. Consulting the closed
    /// row's consumed seq, the recreate lands at a DISTINCT, higher
    /// version_start (working(1,3)); the delete row stays closed at [w1,w2).
    /// BEFORE the fix the recreate reused version_start working(1,1), the exact
    /// key the closed row occupies, and the upsert cleared its `version_end`.
    #[tokio::test]
    async fn tools_gdd_create_delete_recreate_does_not_resurrect_the_closed_row() {
        let dir = tempfile::tempdir().unwrap();
        let path_str = "main.go".to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact)
            .segment(path_str.as_str())
            .build();
        let server = empty_server(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;

        create(&server, &artifact, &path_str, SRC).await; // opens working(1, 1)
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: path_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("delete leg"); // closes working(1,1) at working(1, 2)
        create(&server, &artifact, &path_str, SRC).await; // reopens working(1, 3)

        let reopened = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(
            reopened.version.version_start,
            Snapshot::working(1, 3).unwrap(),
            "recreate lands at a fresh version_start, never reusing the closed key"
        );

        // The closed delete row still resolves at its prior working as_of and is
        // STILL closed — never resurrected to an open HEAD row by the upsert.
        let at1: Vec<Node> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(scope.clone()),
                file_path: Some(Utf8PathBuf::from(path_str.clone())),
                snapshot: Some(SnapshotPredicate::at(Snapshot::working(1, 1).unwrap())),
                ..Default::default()
            })
            .map(|r| r.expect("row"))
            .collect()
            .await;
        let closed = at1
            .iter()
            .find(|n| n.core.id == id)
            .expect("closed delete row still resolvable at working(1,1)");
        assert_eq!(
            closed.version.version_start,
            Snapshot::working(1, 1).unwrap()
        );
        assert_eq!(
            closed.version.version_end,
            Some(Snapshot::working(1, 2).unwrap()),
            "delete row stays closed — the ON CONFLICT upsert never reopened it"
        );
        assert_no_overlap_for(&server, &scope, &id, &path_str, 3).await;
    }

    /// V2b-F1 move-dest case: moving a file INTO a previously-deleted path opens
    /// the destination node ABOVE its OWN closed history. The dest path lives
    /// (create working(1,1)) then dies (delete closes at working(1,2)); a later
    /// move onto it must clear that closed [w1,w2) row, opening the dest at
    /// working(1,3) — never a fixed seq that would overlap the closed row.
    #[tokio::test]
    async fn tools_gdd_move_into_previously_deleted_path_opens_above_closed_history() {
        let dir = tempfile::tempdir().unwrap();
        let dst_str = "dst.go".to_string();
        let src_str = "src.go".to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let dst_id = NodeIdBuilder::new(&artifact)
            .segment(dst_str.as_str())
            .build();
        let server = empty_server(ScopeBinding::unrestricted()).await;
        record_root(&server, &artifact, dir.path()).await;

        // Dst path lives then dies — leaves a CLOSED row at dst_id.
        create(&server, &artifact, &dst_str, SRC).await; // dst working(1, 1)
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: dst_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("delete dst"); // dst closed [w1, w2)

        // A fresh source, then move it ONTO the dead dst path.
        create(&server, &artifact, &src_str, SRC).await; // src working(1, 1)
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::MoveFile {
                    from: src_str.clone(),
                    to: dst_str.clone(),
                    expected_raw_hash: RAW_HASH.to_string(),
                },
            ))
            .await
            .expect("move leg");

        let reopened = server.storage().get_node(&scope, &dst_id).await.unwrap();
        assert_eq!(
            reopened.version.version_start,
            Snapshot::working(1, 3).unwrap(),
            "dest opens above its own closed delete row (working(1,2)), not at seq 1"
        );
        assert_no_overlap_for(&server, &scope, &dst_id, &dst_str, 4).await;
    }

    // ---- T2 trust gate (DL-1/DL-10/DL-12) ----

    /// The load-bearing refusal: with a trust gate that trusts NOTHING (empty
    /// table → `Unknown`), EVERY gdd leg — edit_region, create_file,
    /// delete_file, move_file — refuses with the typed
    /// `McpError::UntrustedRepo{reason: Asked}` and writes NOTHING to disk.
    /// A headless agent cannot self-grant, so `Unknown` is a hard refuse.
    #[tokio::test]
    async fn tools_gdd_untrusted_repo_refuses_every_leg_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let existing = dir.path().join("main.go");
        std::fs::write(&existing, SRC).unwrap();
        let existing_str = existing.to_str().unwrap().to_string();
        let new_path = dir.path().join("new.go");

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &existing_str, "code.Function");

        // Storage seeded so edit_region can RESOLVE the node (a storage read is
        // fine); the trust gate over an empty table refuses before any fs write.
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        publish_fixture_base(&storage, &self::artifact()).await;
        storage
            .apply(ChangeSet {
                position: fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![n],
                edges: Vec::new(),
            })
            .await
            .expect("apply");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(empty_trust().await);
        record_root(&server, &artifact, dir.path()).await;
        let new_str = "new.go".to_string();
        let existing_rel = "main.go".to_string();

        // edit_region — file bytes untouched.
        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            ))
            .await
            .expect_err("edit_region on untrusted repo must refuse");
        assert!(
            matches!(
                err,
                GddToolError::Scope(McpError::UntrustedRepo {
                    reason: Untrusted::Asked,
                    ..
                })
            ),
            "{err}"
        );
        assert_eq!(
            std::fs::read_to_string(&existing).unwrap(),
            SRC,
            "edit_region wrote nothing"
        );

        // create_file — nothing created.
        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: new_str.clone(),
                    content: SRC.into(),
                },
            ))
            .await
            .expect_err("create_file on untrusted repo must refuse");
        assert!(
            matches!(err, GddToolError::Scope(McpError::UntrustedRepo { .. })),
            "{err}"
        );
        assert!(!new_path.exists(), "create_file wrote nothing");

        // delete_file — nothing unlinked.
        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::DeleteFile {
                    path: existing_rel.clone(),
                    expected_raw_hash: RAW_HASH.into(),
                },
            ))
            .await
            .expect_err("delete_file on untrusted repo must refuse");
        assert!(
            matches!(err, GddToolError::Scope(McpError::UntrustedRepo { .. })),
            "{err}"
        );
        assert!(existing.exists(), "delete_file unlinked nothing");

        // move_file — nothing relocated.
        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::MoveFile {
                    from: existing_rel.clone(),
                    to: new_str.clone(),
                    expected_raw_hash: RAW_HASH.into(),
                },
            ))
            .await
            .expect_err("move_file on untrusted repo must refuse");
        assert!(
            matches!(err, GddToolError::Scope(McpError::UntrustedRepo { .. })),
            "{err}"
        );
        assert!(
            existing.exists() && !new_path.exists(),
            "move_file relocated nothing"
        );
    }

    /// A DEEPER `Denied` decision (not merely absent) also refuses, carrying
    /// `decision: Denied` — a carved-out untrusted hole is honored even if a
    /// shallower trust exists (deepest-ancestor-wins from T1).
    #[tokio::test]
    async fn tools_gdd_denied_repo_refuses_with_denied_decision() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = "new.go".to_string();
        let artifact = artifact();

        let canon = std::fs::canonicalize(dir.path()).unwrap();
        let db = SettingsDb::open_in_memory().await.unwrap();
        db.trust_set(
            Utf8PathBuf::from_path_buf(canon).unwrap(),
            TrustKind::Dir,
            TrustDecision::Denied,
        )
        .await
        .unwrap();

        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        publish_fixture_base(&storage, &self::artifact()).await;
        publish_fixture_base(
            &storage,
            &ArtifactRef::new("github.com/me/A", "main").unwrap(),
        )
        .await;
        publish_fixture_base(&storage, &corpus_concept_namespace()).await;
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(TrustGate::new(db));
        record_root(&server, &artifact, dir.path()).await;

        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: path_str,
                    content: SRC.into(),
                },
            ))
            .await
            .expect_err("create on a denied repo must refuse");
        assert!(
            matches!(
                err,
                GddToolError::Scope(McpError::UntrustedRepo {
                    reason: Untrusted::Denied,
                    ..
                })
            ),
            "{err}"
        );
        assert!(!path.exists(), "denied create wrote nothing");
    }

    /// DL-12: the gate CANONICALIZES before the (lexical) trust check. Only the
    /// REAL canonical repo root is trusted; the leg is driven through a SYMLINK
    /// path that is NOT lexically under the trusted root. Canonicalization
    /// resolves the symlink FIRST, so the create resolves `Trusted` and lands —
    /// proving the symlink-escape is closed (had the raw lexical path been
    /// checked, it would have been `Unknown` and refused).
    #[tokio::test]
    async fn tools_gdd_trust_gate_canonicalizes_symlinked_repo_root_before_check() {
        let real = tempfile::tempdir().unwrap();
        let link_parent = tempfile::tempdir().unwrap();
        let link = link_parent.path().join("link");
        std::os::unix::fs::symlink(real.path(), &link).unwrap();

        // Trust ONLY the real canonical root — never the symlink path.
        let canon_real = std::fs::canonicalize(real.path()).unwrap();
        let db = SettingsDb::open_in_memory().await.unwrap();
        db.trust_set(
            Utf8PathBuf::from_path_buf(canon_real).unwrap(),
            TrustKind::Dir,
            TrustDecision::Trusted,
        )
        .await
        .unwrap();
        seed_fixture_lsps(&db).await;

        let artifact = artifact();
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        publish_fixture_base(&storage, &artifact).await;
        // The recorded checkout IS the symlink, so the disk path the leg builds
        // is lexically outside the trusted root.
        db.artifact_root_set(
            artifact.artifact_id.as_str(),
            artifact.branch.as_str(),
            Utf8Path::new(link.to_str().unwrap()),
        )
        .await
        .unwrap();
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(TrustGate::new(db));

        // The leaf does not exist yet, so the gate anchors on the (symlinked)
        // parent, canonicalizes IT to the real root, and finds it trusted.
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: "new.go".into(),
                    content: SRC.into(),
                },
            ))
            .await
            .expect("symlinked path canonicalizes to the trusted real root");

        // Bytes landed at the REAL location the symlink resolves to.
        assert_eq!(
            std::fs::read_to_string(real.path().join("new.go")).unwrap(),
            SRC,
            "create landed under the real canonical root"
        );
    }

    // ---- D4c: trust TARGET-BINDING (AF22/sol MAJOR-3) ----

    /// Builds a server whose trust table trusts `root` (canonicalized) and,
    /// optionally, pre-binds it to `bound` — the D4c fixture. Storage is a fresh
    /// in-memory graph.
    async fn server_trusting(root: &std::path::Path, bound: Option<&str>) -> HyllaServer {
        let db = SettingsDb::open_in_memory().await.unwrap();
        let canon = Utf8PathBuf::from_path_buf(std::fs::canonicalize(root).unwrap()).unwrap();
        db.trust_set(&canon, TrustKind::Dir, TrustDecision::Trusted)
            .await
            .unwrap();
        if let Some(art) = bound {
            assert!(db.trust_bind(&canon, art).await.unwrap(), "pre-bind");
        }
        seed_fixture_lsps(&db).await;
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        for id in [
            "github.com/hylla-io/mcp-gdd-fixture",
            "github.com/me/A",
            "github.com/me/B",
            "github.com/me/C",
            "untrusted/B",
            "github.com/me/other",
        ] {
            publish_fixture_base(&storage, &ArtifactRef::new(id, "main").unwrap()).await;
        }
        HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(TrustGate::new(db))
    }

    /// THE sol MAJOR-3 counterexample: a repo whose canonical root is TRUSTED and
    /// bound to artifact "A"; a create leg claiming a DIFFERENT `artifact_id`
    /// ("untrusted/B") is refused with the typed `TrustBindingMismatch` naming
    /// BOTH artifacts, and writes NOTHING to disk. A trusted `repo_path` no
    /// longer grants writing another artifact's rows.
    #[tokio::test]
    async fn tools_gdd_trusted_root_bound_to_a_refuses_artifact_b_and_writes_nothing() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("new.go");
        let path_str = "new.go".to_string();
        let server = server_trusting(dir.path(), Some("github.com/me/A")).await;

        let artifact_b = ArtifactRef::new("untrusted/B", "main").unwrap();
        record_root(&server, &artifact_b, dir.path()).await;
        let err = server
            .run_graph_edit(params(
                &artifact_b,
                GraphEditLeg::CreateFile {
                    path: path_str,
                    content: SRC.into(),
                },
            ))
            .await
            .expect_err("write for artifact B under a root bound to A must refuse");
        match err {
            GddToolError::TrustBindingMismatch {
                ref bound_artifact,
                ref requested_artifact,
                ..
            } => {
                assert_eq!(bound_artifact, "github.com/me/A");
                assert_eq!(requested_artifact, "untrusted/B");
            }
            other => panic!("expected TrustBindingMismatch, got {other}"),
        }
        assert!(!path.exists(), "mismatched-artifact write created nothing");
    }

    /// TOFU: a trusted-but-UNBOUND root records the FIRST artifact that writes
    /// under it (first-write-wins) and passes; a LATER write claiming a
    /// different artifact then mismatches — the binding persisted from the first
    /// write, without any explicit `trust_bind`.
    #[tokio::test]
    async fn tools_gdd_tofu_binds_first_writer_then_rejects_second_artifact() {
        let dir = tempfile::tempdir().unwrap();
        let first = dir.path().join("a.go");
        let second = dir.path().join("b.go");
        // UNBOUND trusted root.
        let server = server_trusting(dir.path(), None).await;

        let art_a = ArtifactRef::new("github.com/me/A", "main").unwrap();
        let art_c = ArtifactRef::new("github.com/me/C", "main").unwrap();
        record_root(&server, &art_a, dir.path()).await;
        record_root(&server, &art_c, dir.path()).await;
        // First write TOFU-binds the root to A.
        server
            .run_graph_edit(params(
                &art_a,
                GraphEditLeg::CreateFile {
                    path: "a.go".into(),
                    content: SRC.into(),
                },
            ))
            .await
            .expect("first write TOFU-binds and lands");
        assert!(first.exists(), "first write landed");

        // Second write, DIFFERENT artifact, same trusted root → mismatch.
        let err = server
            .run_graph_edit(params(
                &art_c,
                GraphEditLeg::CreateFile {
                    path: "b.go".into(),
                    content: SRC.into(),
                },
            ))
            .await
            .expect_err("second artifact under a TOFU-bound root must refuse");
        assert!(
            matches!(err, GddToolError::TrustBindingMismatch { .. }),
            "{err}"
        );
        assert!(!second.exists(), "mismatched second write created nothing");

        // The SAME (bound) artifact still writes fine.
        server
            .run_graph_edit(params(
                &art_a,
                GraphEditLeg::CreateFile {
                    path: "b.go".into(),
                    content: SRC.into(),
                },
            ))
            .await
            .expect("matching artifact still writes");
        assert!(second.exists(), "matching-artifact write landed");
    }

    /// F3(a)/DL-82: a call that PASSES the trust gate but FAILS afterward must
    /// NOT pin the root — the TOFU bind is a POST-WRITE receipt, never the
    /// pre-validation intent. An `add_edge` for artifact A with ABSENT endpoints
    /// fails after the gate; the root stays UNBOUND, so a later SUCCESSFUL write
    /// for a DIFFERENT artifact B binds it (would MISMATCH had the failed A call
    /// pinned the root pre-disk, the old behaviour).
    #[tokio::test]
    async fn tools_gdd_failed_write_does_not_pin_the_root() {
        let (server, dir) = mode2_server().await;
        let rp = repo(&dir);

        let err = server
            .run_add_edge(GraphEditAddEdgeParams {
                repo_path: rp.clone(),
                corpus: false,
                artifact_id: Some("github.com/me/A".into()),
                branch: Some("main".into()),
                from: "absent-a".into(),
                to: "absent-b".into(),
                edge_family: "depends_on".into(),
                relation_kind: Some("calls".into()),
                confidence: 0.5,
                confidence_tier: None,
            })
            .await
            .expect_err("absent endpoints fail AFTER the trust gate");
        assert!(
            matches!(err, GddToolError::Storage(_)),
            "expected a post-gate endpoint failure, got {err}"
        );

        // Root left UNBOUND by the failed A call → a create for a DIFFERENT
        // artifact B now binds it and lands.
        let art_b = ArtifactRef::new("github.com/me/B", "main").unwrap();
        publish_fixture_base(server.storage(), &art_b).await;
        record_root(&server, &art_b, dir.path()).await;
        server
            .run_create_file(
                Scope::Artifact(art_b.clone()),
                art_b,
                "b.go".into(),
                SRC.into(),
            )
            .await
            .expect("failed A write left the root unbound, so B binds and lands");
        assert!(
            dir.path().join("b.go").exists(),
            "B create landed under the (now B-bound) root"
        );
    }

    /// F2 (sol r2 finding-2) at the reserve/settle SEAM: the counterexample race
    /// where two SAME-artifact legs reserve ONE trusted-unbound root. A binds
    /// (Held, refs=1); B (same artifact) ALSO reserves — under the refcount model
    /// it HOLDS a ref (refs=2), it does NOT proceed pin-less. A then FAILS
    /// pre-write and settles-as-release → refs drops to 1 but the binding SURVIVES
    /// for the co-holder B (the exact regression: the old single-CAS release
    /// nulled the whole binding out from under B). B then settles durably → the
    /// pin is permanent, and a RIVAL C is locked out.
    #[tokio::test]
    async fn tools_gdd_reserve_same_artifact_coholder_survives_peer_release() {
        let dir = tempfile::tempdir().unwrap();
        let server = server_trusting(dir.path(), None).await; // trusted, UNBOUND
        let art = ArtifactRef::new("github.com/me/A", "main").unwrap();
        let canon = Utf8PathBuf::from_path_buf(std::fs::canonicalize(dir.path()).unwrap()).unwrap();
        let path = dir.path().join("x.go").to_str().unwrap().to_string();

        // Both legs (SAME artifact) see the root unbound at decision time.
        let plan_a = server.trust_gate(&path, &art).await.unwrap();
        let plan_b = server.trust_gate(&path, &art).await.unwrap();

        // A reserves (binds, refs=1); B reserves and HOLDS a ref (refs=2) — the fix:
        // a same-artifact co-holder is `Held`, never a pin-less `Nothing`.
        let res_a = server.reserve(plan_a, &art).await.unwrap();
        assert!(matches!(res_a, TofuReservation::Held(_)), "A holds a ref");
        let res_b = server.reserve(plan_b, &art).await.unwrap();
        assert!(
            matches!(res_b, TofuReservation::Held(_)),
            "same-artifact co-holder HOLDS a ref (not pin-less), got {res_b:?}"
        );

        // A's write FAILS pre-mutation → settle-as-release. Binding SURVIVES for B.
        let guard_a = ReservationGuard::new(server.trust().cloned(), art.clone(), vec![res_a]);
        let _ = server
            .settle_reservations(
                guard_a,
                false,
                Err::<(), _>(GddToolError::CommitIdentityUnset),
            )
            .await;
        assert!(
            matches!(
                server.trust().unwrap().binding(&canon).await.unwrap(),
                TrustBinding::Trusted { bound_artifact: Some(ref a), .. } if a == art.artifact_id.as_str()
            ),
            "co-holder B keeps the binding alive after A's release"
        );

        // B succeeds durably → permanent pin; a rival C is then locked out.
        let guard_b = ReservationGuard::new(server.trust().cloned(), art.clone(), vec![res_b]);
        let _ = server
            .settle_reservations(guard_b, false, Ok::<(), GddToolError>(()))
            .await;
        let art_c = ArtifactRef::new("github.com/me/C", "main").unwrap();
        record_root(&server, &art_c, dir.path()).await;
        let err = server
            .run_create_file(
                Scope::Artifact(art_c.clone()),
                art_c,
                "c.go".into(),
                SRC.into(),
            )
            .await
            .expect_err("root durably bound to A locks out rival C");
        assert!(
            matches!(err, GddToolError::TrustBindingMismatch { .. }),
            "{err}"
        );
    }

    /// S1 (sol MAJOR): a RIVAL (different-artifact) racer is rejected PRE-mutation,
    /// and a failed winner RELEASES the reserve so the root is reusable.
    /// Deterministic model of the race: both legs pass the DECISION (`trust_gate` →
    /// `Reservable`) while the root is still unbound; A `reserve`s first and WINS;
    /// B `reserve`s and LOSES → `TrustBindingMismatch` before it ever writes (the
    /// counterexample fix); A then `release`s (its write failed) and B binds cleanly.
    #[tokio::test]
    async fn tools_gdd_reserve_rejects_racing_rival_pre_mutation_then_release_frees_root() {
        let dir = tempfile::tempdir().unwrap();
        let server = server_trusting(dir.path(), None).await; // trusted, UNBOUND
        let art_a = ArtifactRef::new("github.com/me/A", "main").unwrap();
        let art_b = ArtifactRef::new("github.com/me/B", "main").unwrap();
        let path = dir.path().join("x.go").to_str().unwrap().to_string();

        // Both legs see the root UNBOUND at DECISION time (the race window): each
        // gets a `Reservable` plan, NO bind taken yet.
        let plan_a = server.trust_gate(&path, &art_a).await.unwrap();
        let plan_b = server.trust_gate(&path, &art_b).await.unwrap();
        assert!(
            matches!(plan_a, TofuPlan::Reservable { .. }),
            "A plan reservable"
        );
        assert!(
            matches!(plan_b, TofuPlan::Reservable { .. }),
            "B plan reservable"
        );

        // A reserves FIRST — wins the pre-write CAS, root pinned to A.
        let res_a = server.reserve(plan_a, &art_a).await.unwrap();
        assert!(
            matches!(res_a, TofuReservation::Held(_)),
            "A won the reserve"
        );

        // B reserves and LOSES the CAS → rejected PRE-mutation (no disk/graph touch),
        // the S1 committed-loser-mutation fix.
        let err = server.reserve(plan_b, &art_b).await.unwrap_err();
        assert!(
            matches!(err, GddToolError::TrustBindingMismatch { .. }),
            "racing rival rejected pre-mutation, got {err}"
        );

        // A's write failed → RELEASE the reserve; the root is unbound again, so a
        // DIFFERENT artifact now binds cleanly (best-effort residue cleanup).
        server.release_reservation(&res_a, &art_a).await;
        let plan_b2 = server.trust_gate(&path, &art_b).await.unwrap();
        let res_b = server.reserve(plan_b2, &art_b).await.unwrap();
        assert!(
            matches!(res_b, TofuReservation::Held(_)),
            "B binds after A released its failed reserve"
        );
    }

    /// F3 (sol r2), EXECUTED retain-arm coverage: `settle_reservations` KEEPS a held
    /// first-write pin when the leg reports a DURABLE mutation already landed
    /// (`durable_mutation: true`) even though the outcome is `Err` whose error is NOT
    /// a git-write receipt (`landed_git_write() == false`). A POST-disk failure (bage
    /// wrote bytes, then a re-ingest/drift/fold step failed) is NOT a pre-write abort,
    /// so releasing would let a rival claim a root the artifact demonstrably wrote
    /// under. Contrast: the SAME error with `durable_mutation: false` (a genuine
    /// pre-mutation abort) RELEASES. Driven at the `settle_reservations` seam directly
    /// for determinism (`CommitIdentityUnset` = a non-landed error, proven by the
    /// `landed_git_write` predicate test).
    #[tokio::test]
    async fn tools_gdd_settle_retains_pin_on_durable_mutation_failure() {
        // RETAIN arm: durable_mutation:true + Err → pin SURVIVES.
        let dir = tempfile::tempdir().unwrap();
        let server = server_trusting(dir.path(), None).await; // trusted, UNBOUND
        let art = ArtifactRef::new("github.com/me/A", "main").unwrap();
        let path = dir.path().join("x.go").to_str().unwrap().to_string();
        let plan = server.trust_gate(&path, &art).await.unwrap();
        let res = server.reserve(plan, &art).await.unwrap();
        assert!(matches!(res, TofuReservation::Held(_)), "A pinned the root");

        let guard = ReservationGuard::new(server.trust().cloned(), art.clone(), vec![res]);
        let settled = server
            .settle_reservations(guard, true, Err::<(), _>(GddToolError::CommitIdentityUnset))
            .await;
        assert!(
            matches!(settled, Err(GddToolError::CommitIdentityUnset)),
            "settle returns the leg's own error unchanged"
        );
        let canon = Utf8PathBuf::from_path_buf(std::fs::canonicalize(dir.path()).unwrap()).unwrap();
        let binding = server.trust().unwrap().binding(&canon).await.unwrap();
        assert!(
            matches!(
                binding,
                TrustBinding::Trusted { bound_artifact: Some(ref a), .. } if a == art.artifact_id.as_str()
            ),
            "durable-mutation failure RETAINED the pin (rival cannot claim it), got {binding:?}"
        );

        // CONTRAST arm: durable_mutation:false + the SAME error → pin RELEASED.
        let dir2 = tempfile::tempdir().unwrap();
        let server2 = server_trusting(dir2.path(), None).await;
        let path2 = dir2.path().join("y.go").to_str().unwrap().to_string();
        let plan2 = server2.trust_gate(&path2, &art).await.unwrap();
        let res2 = server2.reserve(plan2, &art).await.unwrap();
        assert!(matches!(res2, TofuReservation::Held(_)));
        let guard2 = ReservationGuard::new(server2.trust().cloned(), art.clone(), vec![res2]);
        let _ = server2
            .settle_reservations(
                guard2,
                false,
                Err::<(), _>(GddToolError::CommitIdentityUnset),
            )
            .await;
        let canon2 =
            Utf8PathBuf::from_path_buf(std::fs::canonicalize(dir2.path()).unwrap()).unwrap();
        let binding2 = server2.trust().unwrap().binding(&canon2).await.unwrap();
        assert!(
            matches!(
                binding2,
                TrustBinding::Trusted {
                    bound_artifact: None,
                    ..
                }
            ),
            "pre-mutation failure RELEASED the pin, got {binding2:?}"
        );
    }

    /// F2 (sol r3 finding 2), EXECUTED success-path settle: a SUCCESSFUL graph
    /// leg MUST promote its in-flight reserve to the durable TOFU pin — before the
    /// fix `add_node` (and the other 4 mutate legs) returned `Ok` WITHOUT settling,
    /// leaving `reserve_refs > 0, bound_durable = 0` on a leg that DID write, which
    /// the next open would then reap and unbind (handing the root to a rival).
    /// After the fix the success path routes through `settle_reservations`, so the
    /// root is left `reserve_refs = 0, bound_durable = 1` (a permanent claim).
    #[tokio::test]
    async fn tools_gdd_successful_leg_settles_reserve_durable() {
        let dir = tempfile::tempdir().unwrap();
        let db = SettingsDb::open_in_memory().await.unwrap();
        let root = Utf8PathBuf::from_path_buf(std::fs::canonicalize(dir.path()).unwrap()).unwrap();
        // Trusted + UNBOUND: the successful leg is the first-writer that TOFU-binds.
        db.trust_set(&root, TrustKind::Dir, TrustDecision::Trusted)
            .await
            .unwrap();
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        publish_fixture_base(&storage, &self::artifact()).await;
        publish_fixture_base(
            &storage,
            &ArtifactRef::new("github.com/me/A", "main").unwrap(),
        )
        .await;
        publish_fixture_base(&storage, &corpus_concept_namespace()).await;
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(TrustGate::new(db.clone()));

        server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: dir.path().to_str().unwrap().to_string(),
                corpus: false,
                artifact_id: Some("github.com/me/A".into()),
                branch: Some("main".into()),
                segment: "meta/a".into(),
                kind: "doc.Note".into(),
                name: "n".into(),
                content: None,
            })
            .await
            .expect("add_node lands and settles its reserve");

        // The success path SETTLED durably: refs back to 0, pin permanent.
        let row = db
            .trust_list(None)
            .await
            .unwrap()
            .items
            .into_iter()
            .find(|t| t.path == root)
            .expect("root row");
        assert_eq!(
            row.reserve_refs, 0,
            "successful leg settled its reserve (finding 2: was left > 0, reaped on next open)"
        );
        assert!(
            row.bound_durable,
            "successful leg marked the pin durable (finding 2: was left non-durable)"
        );
        assert_eq!(
            row.artifact_id.as_deref(),
            Some("github.com/me/A"),
            "the leg's artifact holds the durable pin"
        );
    }

    /// sol r4 finding 1: when the leg ALREADY failed post-mutation
    /// (`durable_mutation: true` ⇒ RETAIN) AND the durable settle ALSO fails, the
    /// settle failure must NOT vanish. The leg's OWN error stays PRIMARY (it is the
    /// actionable fault; the retained `reserve_refs > 0` still protects the
    /// binding), but the settle failure is emitted as a `tracing::error` — before
    /// the fix the `&& outcome.is_ok()` guard dropped it with zero trace, leaving a
    /// `reserve_refs > 0, bound_durable = 0` root undiagnosable. Locked on BOTH
    /// axes: the returned error is the leg's own (not `DurableSettleFailed`), AND a
    /// thread-local subscriber observes the ERROR event.
    #[tokio::test]
    async fn tools_gdd_failing_leg_settle_failure_is_traced_primary_preserved() {
        /// Minimal thread-local subscriber: flips a flag on any ERROR-level event.
        struct ErrorFlag(std::sync::Arc<std::sync::atomic::AtomicBool>);
        impl tracing::Subscriber for ErrorFlag {
            fn enabled(&self, _m: &tracing::Metadata<'_>) -> bool {
                true
            }
            fn new_span(&self, _s: &tracing::span::Attributes<'_>) -> tracing::span::Id {
                tracing::span::Id::from_u64(1)
            }
            fn record(&self, _s: &tracing::span::Id, _v: &tracing::span::Record<'_>) {}
            fn record_follows_from(&self, _s: &tracing::span::Id, _f: &tracing::span::Id) {}
            fn event(&self, event: &tracing::Event<'_>) {
                if *event.metadata().level() == tracing::Level::ERROR {
                    self.0.store(true, std::sync::atomic::Ordering::SeqCst);
                }
            }
            fn enter(&self, _s: &tracing::span::Id) {}
            fn exit(&self, _s: &tracing::span::Id) {}
        }

        let dir = tempfile::tempdir().unwrap();
        let db = SettingsDb::open_in_memory().await.unwrap();
        let root = Utf8PathBuf::from_path_buf(std::fs::canonicalize(dir.path()).unwrap()).unwrap();
        db.trust_set(&root, TrustKind::Dir, TrustDecision::Trusted)
            .await
            .unwrap();
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        publish_fixture_base(&storage, &self::artifact()).await;
        publish_fixture_base(
            &storage,
            &ArtifactRef::new("github.com/me/A", "main").unwrap(),
        )
        .await;
        publish_fixture_base(&storage, &corpus_concept_namespace()).await;
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(TrustGate::new(db.clone()));

        let art = ArtifactRef::new("github.com/me/A", "main").unwrap();
        let path = dir.path().join("x.go").to_str().unwrap().to_string();
        let plan = server.trust_gate(&path, &art).await.unwrap();
        let res = server.reserve(plan, &art).await.unwrap();
        assert!(matches!(res, TofuReservation::Held(_)), "A pinned the root");

        // Consume the in-flight ref out from under the settle: a later
        // `trust_settle_durable` now finds `reserve_refs = 0` ⇒ TrustReleaseNotHeld
        // (a deterministic settle-driver failure on the already-failing leg).
        db.trust_settle_durable(&root, art.artifact_id.as_str())
            .await
            .expect("pre-consume the reserve");

        let reservation_guard =
            ReservationGuard::new(server.trust().cloned(), art.clone(), vec![res]);
        let flag = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(false));
        let _guard = tracing::subscriber::set_default(ErrorFlag(flag.clone()));
        let settled = server
            .settle_reservations(
                reservation_guard,
                true, // durable_mutation ⇒ RETAIN, so settle is ATTEMPTED
                Err::<(), _>(GddToolError::CommitIdentityUnset),
            )
            .await;

        assert!(
            matches!(settled, Err(GddToolError::CommitIdentityUnset)),
            "leg's own error stays PRIMARY (not overwritten by DurableSettleFailed), got {settled:?}"
        );
        assert!(
            flag.load(std::sync::atomic::Ordering::SeqCst),
            "the secondary settle failure was surfaced via tracing::error (not silently dropped)"
        );
    }

    /// F1 (sol r2): a `Reservable` plan carries the canonical write TARGET, not
    /// just the matched ancestor root, and `reserve` rechecks the TARGET's
    /// EFFECTIVE decision (deepest-ancestor resolve) on the CAS-winner. A subtree
    /// DENY landing DEEPER than the bound root yet ANCESTOR of the target in the
    /// gate->reserve window must REJECT pre-mutation and RELEASE the just-won root
    /// pin — before this fix the CAS-winner returned `Held` immediately, rechecking
    /// only the (still-trusted) ancestor root, and the write proceeded into the
    /// now-denied subtree.
    #[tokio::test]
    async fn tools_gdd_reservable_rechecks_target_subtree_deny_rejects_and_releases_root() {
        let dir = tempfile::tempdir().unwrap();
        let db = SettingsDb::open_in_memory().await.unwrap();
        let root = Utf8PathBuf::from_path_buf(std::fs::canonicalize(dir.path()).unwrap()).unwrap();
        db.trust_set(&root, TrustKind::Dir, TrustDecision::Trusted)
            .await
            .unwrap();
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        publish_fixture_base(&storage, &self::artifact()).await;
        publish_fixture_base(
            &storage,
            &ArtifactRef::new("github.com/me/A", "main").unwrap(),
        )
        .await;
        publish_fixture_base(&storage, &corpus_concept_namespace()).await;
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(TrustGate::new(db.clone()));

        // Target lives under a /secret subtree (parent must exist for the trust
        // canonicalization; the file itself need not).
        let secret_dir = dir.path().join("secret");
        std::fs::create_dir_all(&secret_dir).unwrap();
        let target = secret_dir.join("f.go").to_str().unwrap().to_string();
        let art = ArtifactRef::new("github.com/me/A", "main").unwrap();

        // Gate sees the whole tree trusted+unbound → Reservable{root, target}.
        let plan = server.trust_gate(&target, &art).await.unwrap();
        assert!(
            matches!(plan, TofuPlan::Reservable { .. }),
            "reservable plan"
        );

        // A DENY lands on the /secret subtree in the gate->reserve window: deeper
        // than the matched root, ancestor of the target.
        let secret_canon =
            Utf8PathBuf::from_path_buf(std::fs::canonicalize(&secret_dir).unwrap()).unwrap();
        db.trust_set(&secret_canon, TrustKind::Dir, TrustDecision::Denied)
            .await
            .unwrap();

        // reserve wins the root CAS, rechecks the TARGET (now Denied) → REJECT.
        let err = server
            .reserve(plan, &art)
            .await
            .expect_err("subtree deny on the target must reject the reserve");
        assert!(
            matches!(
                err,
                GddToolError::Scope(McpError::UntrustedRepo {
                    reason: Untrusted::Denied,
                    ..
                })
            ),
            "target-decision recheck rejects Denied, got {err}"
        );

        // Zero residue: the CAS-winner released the root pin on reject.
        let binding = db.trust_binding(&root).await.unwrap();
        assert!(
            matches!(
                binding,
                TrustBinding::Trusted {
                    bound_artifact: None,
                    ..
                }
            ),
            "rejected reserve left the root UNBOUND (pin released), got {binding:?}"
        );
    }

    /// sol r3 finding 3 + re-QA finding 4 (EXECUTED deeper!=root coverage): a
    /// trusted-UNBOUND row lands DEEPER than the plan's matched ancestor in the
    /// gate->reserve window and becomes the target's EFFECTIVE root. `reserve` must
    /// re-acquire THAT deeper root (holding a ref on the ACTUAL authority a
    /// co-holder could otherwise release to a rival) and RELEASE the shadowed
    /// ancestor pin — NOT return the ancestor. A regression reverting the
    /// `reacquire_effective_root` step (sol's counterexample) fails HERE: it would
    /// return `Held(ancestor)` and leave the deeper row unpinned.
    #[tokio::test]
    async fn tools_gdd_reserve_reacquires_deeper_unbound_root_releases_ancestor() {
        let dir = tempfile::tempdir().unwrap();
        let db = SettingsDb::open_in_memory().await.unwrap();
        let root = Utf8PathBuf::from_path_buf(std::fs::canonicalize(dir.path()).unwrap()).unwrap();
        db.trust_set(&root, TrustKind::Dir, TrustDecision::Trusted)
            .await
            .unwrap();
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        publish_fixture_base(&storage, &self::artifact()).await;
        publish_fixture_base(
            &storage,
            &ArtifactRef::new("github.com/me/A", "main").unwrap(),
        )
        .await;
        publish_fixture_base(&storage, &corpus_concept_namespace()).await;
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(TrustGate::new(db.clone()));

        let deeper_dir = dir.path().join("sub");
        std::fs::create_dir_all(&deeper_dir).unwrap();
        let target = deeper_dir.join("f.go").to_str().unwrap().to_string();
        let art = ArtifactRef::new("github.com/me/A", "main").unwrap();

        // Plan matches the ANCESTOR root (`sub` not yet trusted).
        let plan = server.trust_gate(&target, &art).await.unwrap();
        assert!(matches!(plan, TofuPlan::Reservable { .. }), "reservable");

        // A deeper trusted+UNBOUND row lands in the gate->reserve window.
        let deeper_canon =
            Utf8PathBuf::from_path_buf(std::fs::canonicalize(&deeper_dir).unwrap()).unwrap();
        db.trust_set(&deeper_canon, TrustKind::Dir, TrustDecision::Trusted)
            .await
            .unwrap();

        let res = server.reserve(plan, &art).await.expect("reserve succeeds");
        assert!(
            matches!(res, TofuReservation::Held(ref r) if *r == deeper_canon),
            "reserve returned the DEEPER effective root, got {res:?}"
        );

        let items = db.trust_list(None).await.unwrap().items;
        let anc = items.iter().find(|t| t.path == root).expect("ancestor row");
        assert_eq!(anc.reserve_refs, 0, "ancestor pin RELEASED");
        assert!(
            anc.artifact_id.is_none(),
            "ancestor unbound after release, got {:?}",
            anc.artifact_id
        );
        let deep = items
            .iter()
            .find(|t| t.path == deeper_canon)
            .expect("deeper row");
        assert_eq!(deep.reserve_refs, 1, "deeper effective root PINNED");
        assert_eq!(
            deep.artifact_id.as_deref(),
            Some("github.com/me/A"),
            "deeper root bound to the writer"
        );
    }

    /// sol r3 re-QA finding 1: the SAME-artifact-bound deeper arm
    /// (`Some(bound == requested)`) must ALSO re-acquire the deeper effective root
    /// (bumping a co-holder's ref) and release the ancestor — a deeper row a
    /// co-holder bound to THIS artifact could still be released by that co-holder,
    /// so the caller must not proceed on the shadowed ancestor alone.
    #[tokio::test]
    async fn tools_gdd_reserve_reacquires_deeper_same_artifact_root() {
        let dir = tempfile::tempdir().unwrap();
        let db = SettingsDb::open_in_memory().await.unwrap();
        let root = Utf8PathBuf::from_path_buf(std::fs::canonicalize(dir.path()).unwrap()).unwrap();
        db.trust_set(&root, TrustKind::Dir, TrustDecision::Trusted)
            .await
            .unwrap();
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        publish_fixture_base(&storage, &self::artifact()).await;
        publish_fixture_base(
            &storage,
            &ArtifactRef::new("github.com/me/A", "main").unwrap(),
        )
        .await;
        publish_fixture_base(&storage, &corpus_concept_namespace()).await;
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(TrustGate::new(db.clone()));

        let deeper_dir = dir.path().join("sub");
        std::fs::create_dir_all(&deeper_dir).unwrap();
        let target = deeper_dir.join("f.go").to_str().unwrap().to_string();
        let art = ArtifactRef::new("github.com/me/A", "main").unwrap();
        let plan = server.trust_gate(&target, &art).await.unwrap();

        // Deeper row lands trusted AND already bound to THIS artifact (a co-holder).
        let deeper_canon =
            Utf8PathBuf::from_path_buf(std::fs::canonicalize(&deeper_dir).unwrap()).unwrap();
        db.trust_set(&deeper_canon, TrustKind::Dir, TrustDecision::Trusted)
            .await
            .unwrap();
        db.trust_bind(&deeper_canon, art.artifact_id.as_str())
            .await
            .unwrap();

        let res = server.reserve(plan, &art).await.expect("reserve succeeds");
        assert!(
            matches!(res, TofuReservation::Held(ref r) if *r == deeper_canon),
            "same-artifact deeper arm returned the DEEPER root, got {res:?}"
        );
        let items = db.trust_list(None).await.unwrap().items;
        let anc = items.iter().find(|t| t.path == root).expect("ancestor row");
        assert_eq!(anc.reserve_refs, 0, "ancestor pin RELEASED");
        assert!(anc.artifact_id.is_none(), "ancestor unbound after release");
        let deep = items
            .iter()
            .find(|t| t.path == deeper_canon)
            .expect("deeper row");
        assert_eq!(deep.reserve_refs, 1, "co-holder bump on the deeper root");
        assert_eq!(deep.artifact_id.as_deref(), Some("github.com/me/A"));
    }

    /// sol r3 re-QA finding 7 (+ finding 2) wire contract: `DurableSettleFailed`
    /// converts to rmcp `internal_error` carrying the stable tag
    /// `durable_settle_failed`, `mutation_landed: true`, and the `root` — so a
    /// client never re-drives the write believing it was rejected, and (finding 7)
    /// the recovery is machine-branchable, never a message string-parse.
    #[test]
    fn durable_settle_failed_carries_machine_tag_and_mutation_landed() {
        let err = GddToolError::DurableSettleFailed {
            root: "/repo/root".into(),
            source: hylla_settings::SettingsError::CorruptRow("driver down".into()),
        };
        // Not a post-git-write variant: it is a settle fault, not a landed commit.
        assert!(!err.landed_git_write());
        let data = rmcp::ErrorData::from(err);
        assert_eq!(
            data.code,
            rmcp::model::ErrorCode::INTERNAL_ERROR,
            "a server-side settle fault is internal_error, not caller-fault"
        );
        let payload = data.data.expect("structured payload");
        assert_eq!(payload["hylla_error"], "durable_settle_failed");
        assert_eq!(payload["mutation_landed"], true);
        assert_eq!(payload["root"], "/repo/root");
    }

    /// F3(c)/DL-82: the corpus SENTINEL is binding-EXEMPT. A `corpus:true` edit
    /// under a trusted root neither BINDS nor MATCHES the artifact binding, so a
    /// real-artifact edit under the SAME root still binds normally — corpus + a
    /// real artifact COEXIST under one root (not mutually exclusive). The binding
    /// is the REAL artifact: a different artifact then mismatches, and a further
    /// corpus edit still passes.
    #[tokio::test]
    async fn tools_gdd_corpus_edit_is_binding_exempt_real_artifact_binds() {
        let (server, dir) = mode2_server().await;
        let rp = repo(&dir);

        // (1) corpus edit — trusted, exempt from binding (no pin).
        server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: rp.clone(),
                corpus: true,
                artifact_id: None,
                branch: None,
                segment: "concept/x".into(),
                kind: "concept.Concept".into(),
                name: "x".into(),
                content: None,
            })
            .await
            .expect("corpus edit under a trusted root is binding-exempt");

        // (2) a real artifact A edit under the SAME root binds A — corpus did NOT
        // pre-empt the binding.
        server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: rp.clone(),
                corpus: false,
                artifact_id: Some("github.com/me/A".into()),
                branch: Some("main".into()),
                segment: "meta/a".into(),
                kind: "doc.Note".into(),
                name: "n".into(),
                content: None,
            })
            .await
            .expect("artifact A edit binds the root (corpus did not)");

        // B needs a valid base so its refusal discriminates the trust binding.
        publish_fixture_base(
            server.storage(),
            &ArtifactRef::new("github.com/me/B", "main").unwrap(),
        )
        .await;
        // (3) the binding IS A: a DIFFERENT artifact B under the same root
        // mismatches (proving the corpus edit never claimed the binding).
        let err = server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: rp.clone(),
                corpus: false,
                artifact_id: Some("github.com/me/B".into()),
                branch: Some("main".into()),
                segment: "meta/b".into(),
                kind: "doc.Note".into(),
                name: "n".into(),
                content: None,
            })
            .await
            .expect_err("root bound to A, B must mismatch");
        assert!(
            matches!(err, GddToolError::TrustBindingMismatch { .. }),
            "expected TrustBindingMismatch, got {err}"
        );

        // (4) a corpus edit STILL passes alongside the now-bound artifact.
        server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: rp,
                corpus: true,
                artifact_id: None,
                branch: None,
                segment: "concept/y".into(),
                kind: "concept.Concept".into(),
                name: "y".into(),
                content: None,
            })
            .await
            .expect("corpus edit coexists with a bound artifact under one root");
    }

    /// F4 CORPUS RECHECK (re-QA MINOR): the binding-EXEMPT corpus sentinel STILL
    /// owes a write-time DECISION recheck — a trust REVOKE landing in the
    /// gate->write window must reject the corpus write, not sail through on the
    /// stale gate decision. Models the window directly: `trust_gate` yields
    /// `CorpusRecheck` while trusted; the root is then REVOKED (Denied); `reserve`
    /// re-reads the DECISION (binding ignored) and rejects LOUD `UntrustedRepo`.
    #[tokio::test]
    async fn tools_gdd_corpus_reserve_rechecks_decision_revoke_in_window_rejects() {
        let dir = tempfile::tempdir().unwrap();
        let canon = Utf8PathBuf::from_path_buf(std::fs::canonicalize(dir.path()).unwrap()).unwrap();
        let db = SettingsDb::open_in_memory().await.unwrap();
        db.trust_set(&canon, TrustKind::Dir, TrustDecision::Trusted)
            .await
            .unwrap();
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        publish_fixture_base(&storage, &self::artifact()).await;
        publish_fixture_base(
            &storage,
            &ArtifactRef::new("github.com/me/A", "main").unwrap(),
        )
        .await;
        publish_fixture_base(&storage, &corpus_concept_namespace()).await;
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(TrustGate::new(db.clone()));

        // Gate DECISION passes (trusted) → a binding-exempt corpus plan carrying the
        // root for the write-time recheck.
        let sentinel = corpus_concept_namespace();
        let plan = server.trust_gate(canon.as_str(), &sentinel).await.unwrap();
        assert!(
            matches!(plan, TofuPlan::CorpusRecheck(_)),
            "corpus sentinel plans a decision recheck, got {plan:?}"
        );

        // REVOKE lands in the gate->write window.
        db.trust_set(&canon, TrustKind::Dir, TrustDecision::Denied)
            .await
            .unwrap();

        // `reserve` re-reads the decision (binding IGNORED) → the revoke rejects.
        let err = server.reserve(plan, &sentinel).await.unwrap_err();
        assert!(
            matches!(
                err,
                GddToolError::Scope(McpError::UntrustedRepo {
                    reason: Untrusted::Denied,
                    ..
                })
            ),
            "a gate->write-window revoke rejects the corpus write, got {err}"
        );
    }

    /// D4c wire contract: `TrustBindingMismatch` converts to rmcp
    /// `invalid_params` carrying the machine tag `trust_binding_mismatch` — a
    /// caller-fault authority violation, never an opaque `internal_error`.
    #[test]
    fn trust_binding_mismatch_carries_the_machine_tag() {
        let err = GddToolError::TrustBindingMismatch {
            root: "/repos/A".into(),
            bound_artifact: "A".into(),
            requested_artifact: "B".into(),
        };
        let data = rmcp::ErrorData::from(err);
        let payload = data.data.expect("data payload");
        assert_eq!(payload["hylla_error"], "trust_binding_mismatch");
    }

    /// F11 (sol MAJOR) wire contract: `PromoteAfterCommit` converts to rmcp
    /// `internal_error` carrying the stable machine tag `promote_after_commit` AND
    /// the structured `commit` hash — so an automated orphan-recovery client reads
    /// the hash off structured data, never string-parses the human message. F3's
    /// `landed_git_write` predicate is asserted alongside (the same variant is the
    /// sole post-git-write failure that must RETAIN the TOFU binding on settle).
    #[test]
    fn promote_after_commit_carries_machine_tag_commit_and_is_post_git_write() {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        let err = GddToolError::PromoteAfterCommit {
            commit: "deadbeefcafe".into(),
            source: hylla_storage::StorageError::DuplicateGitHash {
                artifact,
                git_hash: "deadbeefcafe".into(),
                existing_snapshot: 1,
            },
        };
        // F3: this failure is post-git-write — settle must KEEP the binding.
        assert!(
            err.landed_git_write(),
            "PromoteAfterCommit is a post-git-write failure"
        );
        assert!(
            !GddToolError::CommitIdentityUnset.landed_git_write(),
            "a pre-write failure is not post-git-write"
        );
        let data = rmcp::ErrorData::from(err);
        assert_eq!(
            data.code,
            rmcp::model::ErrorCode::INTERNAL_ERROR,
            "a server-side orphan is internal_error, not caller-fault invalid_params"
        );
        let payload = data.data.expect("structured recovery payload");
        assert_eq!(payload["hylla_error"], "promote_after_commit");
        assert_eq!(payload["commit"], "deadbeefcafe");
    }

    /// A landed-then-dangling edit and a clean session reject need OPPOSITE
    /// recovery — reconcile durable bytes a recovery will revert, versus retry —
    /// so a caller must be able to tell them apart off the wire payload alone,
    /// never by string-parsing a shared generic error.
    #[test]
    fn a_dangling_wal_intent_is_distinguishable_from_a_clean_session_reject() {
        let landed = rmcp::ErrorData::from(GddToolError::PostEditWalDangling {
            path: "/repo/main.go".into(),
            reason: "wal: remove: Permission denied".into(),
        });
        let payload = landed.data.expect("structured recovery payload");
        assert_eq!(payload["hylla_error"], "post_edit_wal_dangling");
        assert_eq!(payload["path"], "/repo/main.go");

        let clean = rmcp::ErrorData::from(GddToolError::Session("lint rejected".into()));
        assert!(
            clean
                .data
                .as_ref()
                .and_then(|d| d.get("hylla_error"))
                .is_none_or(|tag| tag != "post_edit_wal_dangling"),
            "a reject that touched no bytes must not wear the landed tag"
        );
    }

    fn wal_error() -> hylla_gdd::WalError {
        hylla_gdd::WalError::Io {
            op: "remove",
            path: "bage-intent-00.wal".into(),
            source: std::io::Error::from(std::io::ErrorKind::PermissionDenied),
        }
    }

    fn landed_wal_not_cleared() -> CoordinatorError {
        CoordinatorError::LandedWalNotCleared {
            path: "/repo/main.go".into(),
            source: wal_error(),
        }
    }

    fn left_behind(residue: Residue) -> CoordinatorError {
        CoordinatorError::LeftBehind {
            cause: Box::new(CoordinatorError::RegionConflict {
                path: "/repo/main.go".into(),
                reason: "stale region".into(),
            }),
            residue: vec![residue],
        }
    }

    /// The coordinator's landed-then-failed variant must reach the wire under
    /// its own tag; falling through to the generic session arm would tell the
    /// caller to retry an edit that landed.
    #[test]
    fn a_landed_wal_not_cleared_maps_to_the_landed_tool_error() {
        let err = GddToolError::from(landed_wal_not_cleared());
        assert!(
            matches!(
                err,
                GddToolError::PostEditWalDangling { ref path, .. } if path == "/repo/main.go"
            ),
            "{err:?}"
        );
    }

    /// The settle keeps the trusted-root pin only when bytes landed, so the
    /// post-write clear failure must count as landed and a pre-write reject
    /// must not.
    #[test]
    fn a_landed_wal_not_cleared_counts_as_a_landed_edit() {
        assert!(applied_landed_disk(&Err(landed_wal_not_cleared())));
        assert!(!applied_landed_disk(&Err(
            CoordinatorError::RegionConflict {
                path: "/repo/main.go".into(),
                reason: "conflict".into(),
            }
        )));
        assert!(!applied_landed_disk(&Err(CoordinatorError::Session(
            hylla_gdd::SessionError::Conflict {
                path: "/repo/main.go".into(),
                reason: "lint".into(),
            }
        ))));
    }

    /// Residue naming a PATH may still hold the edit's bytes, so the pin is
    /// kept; a stray intent alone left the disk as found, so it is released.
    /// Either way the cause and the residue reach the caller.
    #[test]
    fn a_left_behind_edit_counts_as_landed_only_when_a_path_was_left() {
        let path = |p: &str| p.to_string();
        assert!(applied_landed_disk(&Err(left_behind(
            Residue::ChangedSince {
                path: path("/repo/main.go")
            }
        ))));
        assert!(applied_landed_disk(&Err(left_behind(Residue::NotUndone {
            path: path("/repo/main.go"),
            source: Box::new(hylla_gdd::SessionError::Usage("put-back refused".into())),
        }))));
        assert!(!applied_landed_disk(&Err(left_behind(
            Residue::IntentNotCleared {
                id: "00".into(),
                source: wal_error(),
            }
        ))));

        let text = GddToolError::from(left_behind(Residue::ChangedSince {
            path: path("/repo/main.go"),
        }))
        .to_string();
        assert!(text.contains("stale region"), "{text}");
        assert!(text.contains("left behind"), "{text}");
        assert!(text.contains("changed since"), "{text}");
    }

    /// F4 (sol BLOCKER): a trust decision REVOKED in the gate->write window must be
    /// re-checked at write time. An already-bound root yields a `Reservable` plan
    /// (F2); if the root is DENIED before `reserve` runs, the write-time recheck
    /// refuses it
    /// (`UntrustedRepo` / `Denied`) rather than silently proceeding onto a
    /// now-untrusted target. Locks the already-bound recheck arm the early gate
    /// decision could not cover.
    #[tokio::test]
    async fn tools_gdd_reserve_rechecks_revoked_decision_at_write_time() {
        let dir = tempfile::tempdir().unwrap();
        let db = SettingsDb::open_in_memory().await.unwrap();
        let canon = Utf8PathBuf::from_path_buf(std::fs::canonicalize(dir.path()).unwrap()).unwrap();
        db.trust_set(&canon, TrustKind::Dir, TrustDecision::Trusted)
            .await
            .unwrap();
        let art = ArtifactRef::new("github.com/me/A", "main").unwrap();
        assert!(
            db.trust_bind(&canon, art.artifact_id.as_str())
                .await
                .unwrap(),
            "pre-bind the root to A"
        );
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        publish_fixture_base(&storage, &self::artifact()).await;
        publish_fixture_base(
            &storage,
            &ArtifactRef::new("github.com/me/A", "main").unwrap(),
        )
        .await;
        publish_fixture_base(&storage, &corpus_concept_namespace()).await;
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(TrustGate::new(db.clone()));
        let path = dir.path().to_str().unwrap().to_string();

        // Gate DECISION: already bound to us → Reservable (F2 routes bound-to-me
        // through `reserve` so it holds a refcount AND rechecks at write time).
        let plan = server.trust_gate(&path, &art).await.unwrap();
        assert!(
            matches!(plan, TofuPlan::Reservable { .. }),
            "already-bound plan reserves + rechecks at write time"
        );

        // Trust REVOKED in the gate->write window.
        db.trust_set(&canon, TrustKind::Dir, TrustDecision::Denied)
            .await
            .unwrap();

        // reserve RE-CHECKS at write time → refuses the now-denied root.
        let err = server.reserve(plan, &art).await.unwrap_err();
        assert!(
            matches!(
                err,
                GddToolError::Scope(McpError::UntrustedRepo {
                    reason: Untrusted::Denied,
                    ..
                })
            ),
            "revoked root refused at write time, got {err}"
        );
    }

    /// D4c regression re-run of the DL-12 symlink escape UNDER binding: the
    /// gate still canonicalizes the symlinked path to the real trusted root
    /// BEFORE the binding check, so a create via a symlink whose real target is
    /// the trusted (unbound) root TOFU-binds and lands — the symlink cannot dodge
    /// the binding by presenting an un-canonical path.
    #[tokio::test]
    async fn tools_gdd_binding_check_runs_on_canonicalized_symlink_path() {
        let real = tempfile::tempdir().unwrap();
        let link_parent = tempfile::tempdir().unwrap();
        let link = link_parent.path().join("link");
        std::os::unix::fs::symlink(real.path(), &link).unwrap();
        // Trust ONLY the real root, UNBOUND.
        let server = server_trusting(real.path(), None).await;

        let artifact = artifact();
        let other = ArtifactRef::new("github.com/me/other", "main").unwrap();
        // Both checkouts are recorded AS the symlink, so every disk path the legs
        // build is lexically outside the trusted root.
        let link_utf8 = Utf8Path::new(link.to_str().unwrap());
        let db = &server.trust().unwrap().db;
        for art in [&artifact, &other] {
            db.artifact_root_set(art.artifact_id.as_str(), art.branch.as_str(), link_utf8)
                .await
                .unwrap();
        }
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: "new.go".into(),
                    content: SRC.into(),
                },
            ))
            .await
            .expect("symlinked path canonicalizes to the trusted root and TOFU-binds");
        assert_eq!(
            std::fs::read_to_string(real.path().join("new.go")).unwrap(),
            SRC
        );
        // A different artifact via the symlink now mismatches the TOFU binding
        // recorded against the REAL root (proving the bind keyed on the canonical
        // root, not the symlink string).
        let err = server
            .run_graph_edit(params(
                &other,
                GraphEditLeg::CreateFile {
                    path: "z.go".into(),
                    content: SRC.into(),
                },
            ))
            .await
            .expect_err("different artifact via symlink must hit the canonical-root binding");
        assert!(
            matches!(err, GddToolError::TrustBindingMismatch { .. }),
            "{err}"
        );
    }

    // ---- D3: mode-2 graph-only `hylla_graph_edit_*` legs ----

    /// A mode-2-ready server (empty graph, trusted temp dir) + a TempDir whose
    /// path is a trusted mode-2 `repo_path` anchor (temp_trust trusts the
    /// canonical system temp root, of which this dir is a subtree).
    async fn mode2_server() -> (HyllaServer, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        publish_fixture_base(&storage, &artifact()).await;
        publish_fixture_base(
            &storage,
            &ArtifactRef::new("github.com/me/A", "main").unwrap(),
        )
        .await;
        publish_fixture_base(&storage, &corpus_concept_namespace()).await;
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(temp_trust().await);
        (server, dir)
    }

    /// Seeds one COMMITTED (band-0 legacy) locator-less node so an edge leg has a
    /// grounded endpoint / an update target.
    async fn seed_committed_node(server: &HyllaServer, scope: &Scope, id: &NodeId, kind: &str) {
        server
            .storage()
            .apply(ChangeSet {
                position: fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![ModelNode {
                    core: NodeCore {
                        id: id.clone(),
                        scope: scope.clone(),
                        kind: kind.into(),
                        name: "n".into(),
                        locator: None,
                        content: None,
                        veracity: None,
                        embedding_rejected: false,
                        external_calls: Vec::new(),
                        split_label: None,
                        structural_only: false,
                    },
                    version: SnapshotWindow::open(Snapshot::new(1)),
                    axes: fixture_axes(),
                    enrichment: None,
                }],
                edges: Vec::new(),
            })
            .await
            .expect("seed node");
    }

    fn repo(dir: &tempfile::TempDir) -> String {
        dir.path().to_str().unwrap().to_string()
    }

    // ---- G1b: a minting leg's pre-check never reads a failed read as absent ----

    /// A server over a FILE-backed corpus, so a test can damage a row through a
    /// second connection, plus the checkout `artifact` is recorded at. Returns
    /// the checkout, the corpus file, and the dir holding it (kept alive).
    async fn file_backed_server(
        artifact: &ArtifactRef,
    ) -> (
        HyllaServer,
        tempfile::TempDir,
        std::path::PathBuf,
        tempfile::TempDir,
    ) {
        let repo = tempfile::tempdir().unwrap();
        let db_dir = tempfile::tempdir().unwrap();
        let db = db_dir.path().join("hylla.db");
        let storage = SqliteStorage::open_local(&db, hylla_model::GraphRole::Corpus, None)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        publish_fixture_base(&storage, artifact).await;
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(temp_trust().await);
        record_root(&server, artifact, repo.path()).await;
        (server, repo, db, db_dir)
    }

    /// The read failure the corrupted row raises, passed up as itself.
    fn assert_corrupt_row_read(err: &GddToolError) {
        assert!(
            matches!(err, GddToolError::Storage(StorageError::Backend(_))),
            "a failed pre-check read must pass up as the storage error, got {err:?}"
        );
        assert!(
            err.to_string().contains("structural_only"),
            "the real cause is named: {err}"
        );
    }

    /// `create_file` over an identity whose open row cannot be read refuses
    /// with that read's error, and creates nothing on disk.
    #[tokio::test]
    async fn tools_gdd_create_file_preflight_read_failure_is_typed_and_writes_nothing() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (server, repo, db, _db_dir) = file_backed_server(&artifact).await;
        let id = NodeIdBuilder::new(&artifact).segment("notes.txt").build();
        seed_committed_node(&server, &scope, &id, "doc.File").await;
        assert_eq!(
            hylla_test_support::fixtures::corrupt_open_node_row(&db, id.as_str()),
            1
        );

        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: "notes.txt".into(),
                    content: "notes\n".into(),
                },
            ))
            .await
            .expect_err("an unreadable identity must refuse the create");
        assert_corrupt_row_read(&err);
        assert!(
            !repo.path().join("notes.txt").exists(),
            "a refused create wrote nothing"
        );
    }

    /// `move_file` onto a destination whose open row cannot be read refuses with
    /// that read's error, and moves nothing.
    #[tokio::test]
    async fn tools_gdd_move_file_preflight_read_failure_is_typed_and_moves_nothing() {
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let (server, repo, db, _db_dir) = file_backed_server(&artifact).await;
        let dest = NodeIdBuilder::new(&artifact).segment("b.go").build();
        seed_committed_node(&server, &scope, &dest, "code.source_file").await;
        create(&server, &artifact, "a.go", SRC).await;
        assert_eq!(
            hylla_test_support::fixtures::corrupt_open_node_row(&db, dest.as_str()),
            1
        );

        let err = server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::MoveFile {
                    from: "a.go".into(),
                    to: "b.go".into(),
                    expected_raw_hash: RAW_HASH.into(),
                },
            ))
            .await
            .expect_err("an unreadable destination must refuse the move");
        assert_corrupt_row_read(&err);
        assert!(repo.path().join("a.go").exists(), "the source stayed");
        assert!(
            !repo.path().join("b.go").exists(),
            "nothing reached the destination"
        );
    }

    /// `add_node` over an identity whose open row cannot be read refuses with
    /// that read's error, and opens no row.
    #[tokio::test]
    async fn tools_gdd_add_node_preflight_read_failure_is_typed_and_opens_nothing() {
        let artifact = ArtifactRef::new("github.com/me/A", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());
        let (server, checkout, db, _db_dir) = file_backed_server(&artifact).await;
        let id = NodeIdBuilder::new(&artifact).segment("meta/a").build();
        seed_committed_node(&server, &scope, &id, "doc.Note").await;
        assert_eq!(
            hylla_test_support::fixtures::corrupt_open_node_row(&db, id.as_str()),
            1
        );

        let err = server
            .run_add_node(cr_add_node(&repo(&checkout), "github.com/me/A", "meta/a"))
            .await
            .expect_err("an unreadable identity must refuse the mint");
        assert_corrupt_row_read(&err);
        assert!(
            server
                .storage()
                .working_band_state(&artifact)
                .await
                .expect("band state")
                .is_none(),
            "a refused mint opened no working row"
        );
    }

    // ---- G5: a Markdown edit keeps every section it does not delete ----

    /// Three levels of nesting, two siblings at each of the lower two.
    const GUIDE_MD: &str = "# Guide\n\nIntro.\n\n## Install\n\nRun it.\n\n### Linux\n\nUse apt.\n\n### Mac\n\nUse brew.\n\n## Usage\n\nCall it.\n";

    /// A server that ingests `GUIDE_MD` for real (the shipped Markdown builder,
    /// real bage, real SQLite) and may then edit it through the GDD legs: one
    /// settings.db is both the ingest's declarations and the trust table, so
    /// the checkout the ingest records is the one the edit leg resolves.
    async fn ingested_markdown_server() -> (HyllaServer, tempfile::TempDir, ArtifactRef) {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage
            .configure_embedding_dim(crate::testing::dimension())
            .expect("configure the declared test vector width");
        storage.ensure_schema().await.expect("ensure_schema");
        let settings = crate::testing::unit_declared_settings().await;
        let canon = std::fs::canonicalize(std::env::temp_dir()).expect("canonicalize temp dir");
        settings
            .trust_set(
                &Utf8PathBuf::from_path_buf(canon).expect("utf8 temp dir"),
                TrustKind::Dir,
                TrustDecision::Trusted,
            )
            .await
            .expect("trust temp dir");
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_settings(settings.clone())
            .with_trust(TrustGate::new(settings));

        let repo = tempfile::tempdir().expect("repo");
        std::fs::write(repo.path().join("guide.md"), GUIDE_MD).expect("write guide.md");
        let artifact = ArtifactRef::new("github.com/hylla-io/gdd-markdown", "main").unwrap();
        ingest_markdown(&server, &repo, &artifact).await;
        (server, repo, artifact)
    }

    /// Ingests the checkout `repo` as `artifact` through the real MCP ingest.
    async fn ingest_markdown(
        server: &HyllaServer,
        repo: &tempfile::TempDir,
        artifact: &ArtifactRef,
    ) {
        let blobs = tempfile::tempdir().expect("blobs");
        server
            .run_ingest(crate::tools::ingest::IngestParams {
                repo: repo.path().to_str().unwrap().to_string(),
                artifact_id: artifact.artifact_id.to_string(),
                branch: "main".into(),
                version: "0.0.1".into(),
                release_scheme: Some(hylla_ingest::position::ReleaseSchemeInput::SemverBitpack),
                blob_root: Some(blobs.path().to_str().unwrap().to_string()),
                mode: crate::tools::ingest::IngestMode::Embeddings,
                artifact_type: "code".into(),
                prompt_profile: "default".into(),
                ignore: Vec::new(),
                split_max_chars: None,
                request_trace_path: None,
                request_trace_capacity: None,
            })
            .await
            .expect("ingest the markdown checkout");
    }

    /// Each open section of `artifact` as (heading, span, region hash): what a
    /// later edit anchors on.
    async fn section_spans(
        server: &HyllaServer,
        artifact: &ArtifactRef,
    ) -> Vec<(String, u64, u64, String)> {
        open_sections(server, artifact)
            .await
            .into_iter()
            .map(|n| {
                let loc = n.core.locator.expect("a section is located");
                (
                    n.core.name.to_string(),
                    loc.start_byte,
                    loc.end_byte,
                    loc.region_hash.as_str().to_owned(),
                )
            })
            .collect()
    }

    /// Every OPEN `doc.Section` row of `artifact`, by heading.
    async fn open_sections(server: &HyllaServer, artifact: &ArtifactRef) -> Vec<ModelNode> {
        let mut out: Vec<ModelNode> = server
            .storage()
            .nodes(NodeQuery {
                scope: Some(Scope::Artifact(artifact.clone())),
                ..Default::default()
            })
            .map(|row| row.expect("node row"))
            .collect::<Vec<_>>()
            .await
            .into_iter()
            .filter(|n| n.core.kind.as_str() == "doc.Section")
            .collect();
        out.sort_by(|a, b| a.core.name.as_str().cmp(b.core.name.as_str()));
        out
    }

    /// Edits the section headed `heading` through the real `edit_region` leg,
    /// replacing `from` with `to` inside it, and returns the new file bytes.
    async fn edit_section(
        server: &HyllaServer,
        repo: &tempfile::TempDir,
        artifact: &ArtifactRef,
        heading: &str,
        from: &str,
        to: &str,
    ) -> Result<String, GddToolError> {
        let section = open_sections(server, artifact)
            .await
            .into_iter()
            .find(|n| n.core.name.as_str() == heading)
            .unwrap_or_else(|| panic!("section {heading} is open"));
        let loc = section.core.locator.clone().expect("a section is located");
        let text = &std::fs::read_to_string(repo.path().join("guide.md")).unwrap()
            [loc.start_byte as usize..loc.end_byte as usize];
        assert!(
            text.contains(from),
            "{from:?} not in section {heading}: {text:?}"
        );
        server
            .run_graph_edit(params(
                artifact,
                GraphEditLeg::EditRegion {
                    node_id: section.core.id.to_string(),
                    new_text: text.replace(from, to),
                },
            ))
            .await?;
        Ok(std::fs::read_to_string(repo.path().join("guide.md")).unwrap())
    }

    /// The graph after an edit is the graph a fresh ingest of the edited file
    /// builds: the same headings, each open once, at the same spans with the
    /// same region hashes. The fresh ingest is a second artifact over the same
    /// checkout, so the oracle is the shipped builder, not this test.
    async fn assert_sections_match_fresh_ingest(
        server: &HyllaServer,
        repo: &tempfile::TempDir,
        artifact: &ArtifactRef,
        fresh_id: &str,
        expected: &[&str],
    ) {
        let edited = section_spans(server, artifact).await;
        let names: Vec<&str> = edited.iter().map(|s| s.0.as_str()).collect();
        assert_eq!(names, expected, "every section open exactly once");
        let fresh = ArtifactRef::new(fresh_id, "main").unwrap();
        ingest_markdown(server, repo, &fresh).await;
        assert_eq!(
            edited,
            section_spans(server, &fresh).await,
            "the edited graph is what a fresh ingest of the same bytes builds"
        );
    }

    /// An edit inside a LEAF sub-section leaves its parent, its sibling and the
    /// other sections open once each, every span matching the file.
    #[tokio::test]
    async fn tools_gdd_markdown_leaf_section_edit_keeps_parent_and_siblings() {
        let (server, repo, artifact) = ingested_markdown_server().await;
        let all = ["Guide", "Install", "Linux", "Mac", "Usage"];
        assert_eq!(
            section_spans(&server, &artifact)
                .await
                .iter()
                .map(|s| s.0.as_str())
                .collect::<Vec<_>>(),
            all,
            "the ingest minted every section"
        );

        let disk = edit_section(
            &server,
            &repo,
            &artifact,
            "Linux",
            "Use apt.",
            "Use apt or dnf.",
        )
        .await
        .expect("a leaf section edit lands");
        assert!(disk.contains("Use apt or dnf."), "{disk}");
        assert_sections_match_fresh_ingest(
            &server,
            &repo,
            &artifact,
            "github.com/hylla-io/fresh-leaf",
            &all,
        )
        .await;
    }

    /// An edit to a section that HOLDS sub-sections keeps those sub-sections
    /// open: three nested levels, all open once each after the edit.
    #[tokio::test]
    async fn tools_gdd_markdown_parent_section_edit_keeps_nested_sections() {
        let (server, repo, artifact) = ingested_markdown_server().await;
        let all = ["Guide", "Install", "Linux", "Mac", "Usage"];

        let disk = edit_section(
            &server,
            &repo,
            &artifact,
            "Install",
            "Run it.",
            "Run it now.",
        )
        .await
        .expect("a parent section edit lands");
        assert!(disk.contains("Run it now."), "{disk}");
        assert_sections_match_fresh_ingest(
            &server,
            &repo,
            &artifact,
            "github.com/hylla-io/fresh-parent",
            &all,
        )
        .await;

        let disk = edit_section(
            &server,
            &repo,
            &artifact,
            "Guide",
            "Intro.",
            "Intro, longer.",
        )
        .await
        .expect("a top section edit lands");
        assert!(disk.contains("Intro, longer."), "{disk}");
        assert_sections_match_fresh_ingest(
            &server,
            &repo,
            &artifact,
            "github.com/hylla-io/fresh-top",
            &all,
        )
        .await;
    }

    /// An edit that removes ONE sub-section closes that sub-section alone:
    /// its parent and its sibling stay open, matching a fresh ingest.
    #[tokio::test]
    async fn tools_gdd_markdown_edit_dropping_a_sub_section_closes_only_it() {
        let (server, repo, artifact) = ingested_markdown_server().await;
        let disk = edit_section(
            &server,
            &repo,
            &artifact,
            "Install",
            "### Mac\n\nUse brew.\n\n",
            "",
        )
        .await
        .expect("an edit dropping a sub-section lands");
        assert!(!disk.contains("### Mac"), "{disk}");
        assert_sections_match_fresh_ingest(
            &server,
            &repo,
            &artifact,
            "github.com/hylla-io/fresh-drop",
            &["Guide", "Install", "Linux", "Usage"],
        )
        .await;
    }

    /// AC2 + F(planned-ghost/apply-bypass): `add_node` mints a LOCATOR-LESS
    /// working-band row through the Open leg (not a committed `apply` mint), the
    /// content persists, and it opens at `working(1, 1)` — VISIBLE at HEAD yet
    /// uncommitted.
    #[tokio::test]
    async fn tools_gdd_add_node_mints_locatorless_working_row() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());

        let out = server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                segment: "meta/note".into(),
                kind: "doc.Note".into(),
                name: "a note".into(),
                content: Some("body".into()),
            })
            .await
            .expect("add_node");

        let id = NodeIdBuilder::new(&artifact).segment("meta/note").build();
        assert_eq!(out.node_id, id.to_string());
        assert_eq!(out.snapshot, Snapshot::working(1, 1).unwrap().value());

        let node = server.storage().get_node(&scope, &id).await.unwrap();
        assert!(
            node.core.locator.is_none(),
            "graph-only mint is locator-less"
        );
        assert_eq!(node.core.content.as_deref(), Some("body"));
        assert_eq!(node.version.version_start, Snapshot::working(1, 1).unwrap());
        assert!(node.version.version_start.is_working());
    }

    /// F(V2b-F1): a re-add after a mid-session close must NOT resurrect / overlap
    /// the closed delete window — the recreate lands STRICTLY above the closed
    /// history's consumed seq (via `next_working`'s fresh-id closed-history
    /// consult), never blindly at seq 1.
    #[tokio::test]
    async fn tools_gdd_add_node_recreate_lands_above_closed_history() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let mk = || GraphEditAddNodeParams {
            repo_path: repo(&dir),
            corpus: false,
            artifact_id: Some(artifact.artifact_id.to_string()),
            branch: Some(artifact.branch.to_string()),
            segment: "meta/x".into(),
            kind: "doc.Note".into(),
            name: "x".into(),
            content: None,
        };

        server.run_add_node(mk()).await.expect("first add");
        let id = NodeIdBuilder::new(&artifact).segment("meta/x").build();

        // Close the open row directly (a working-band delete), leaving CLOSED
        // history at working(1, 2).
        let node = server.storage().get_node(&scope, &id).await.unwrap();
        server
            .storage()
            .advance_working_set(vec![WorkingSetOp::Close(WorkingClose {
                scope: scope.clone(),
                id: id.clone(),
                expected_snapshot: node.version.version_start,
                expected_region_hash: node.core.content_fingerprint(),
            })])
            .await
            .expect("close");

        let out = server.run_add_node(mk()).await.expect("re-add");
        assert!(
            out.snapshot > Snapshot::working(1, 1).unwrap().value(),
            "recreate lands above closed history, got {}",
            out.snapshot
        );
        let reopened = server.storage().get_node(&scope, &id).await.unwrap();
        assert!(reopened.version.version_start.is_working());
    }

    /// AC3: `add_edge` between two grounded endpoints mints an open working edge
    /// row at `working(1, 1)`, and an `edges()` read-back returns it.
    #[tokio::test]
    async fn tools_gdd_add_edge_mints_open_working_edge() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        let to = NodeIdBuilder::new(&artifact).segment("b").build();
        seed_committed_node(&server, &scope, &from, "code.Function").await;
        seed_committed_node(&server, &scope, &to, "code.Function").await;

        let out = server
            .run_add_edge(GraphEditAddEdgeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                from: from.to_string(),
                to: to.to_string(),
                edge_family: "depends_on".into(),
                relation_kind: Some("calls".into()),
                confidence: 0.5,
                confidence_tier: None,
            })
            .await
            .expect("add_edge");
        assert_eq!(out.snapshot, Snapshot::working(1, 1).unwrap().value());

        let mut stream = server.storage().edges(EdgeQuery {
            scope: Some(scope.clone()),
            kinds: Vec::new(),
            from: Some(from.clone()),
            to: Some(to.clone()),
            snapshot: None,
            axes: None,
        });
        let edge = stream.next().await.expect("edge row").expect("ok");
        assert_eq!(edge.edge_family, EdgeFamily::DependsOn);
        assert_eq!(edge.relation_kind.as_deref(), Some("calls"));
        assert_eq!(edge.version.version_start, Snapshot::working(1, 1).unwrap());
        assert_eq!(edge.confidence_tier, ConfidenceTier::Inferred);
    }

    /// F: an ungrounded edge (a nonexistent endpoint) is a LOUD fail before any
    /// write — never a dangling relationship.
    #[tokio::test]
    async fn tools_gdd_add_edge_endpoint_missing_fails_loud() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        seed_committed_node(&server, &scope, &from, "code.Function").await;
        let to = NodeIdBuilder::new(&artifact).segment("ghost").build();

        let err = server
            .run_add_edge(GraphEditAddEdgeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                from: from.to_string(),
                to: to.to_string(),
                edge_family: "depends_on".into(),
                relation_kind: Some("calls".into()),
                confidence: 0.5,
                confidence_tier: None,
            })
            .await
            .expect_err("ungrounded edge must fail");
        assert!(
            matches!(
                err,
                GddToolError::Storage(StorageError::NodeNotFound { .. })
            ),
            "got {err}"
        );

        let mut stream = server.storage().edges(EdgeQuery {
            scope: Some(scope.clone()),
            kinds: Vec::new(),
            from: Some(from.clone()),
            to: Some(to.clone()),
            snapshot: None,
            axes: None,
        });
        assert!(stream.next().await.is_none(), "no edge landed");
    }

    /// AC4 + F(BackwardOpen dead-end): add → remove → re-add. The re-add's
    /// seq-1 prediction lands behind the closed window's boundary; the single
    /// bounded retry past `BackwardOpen.latest` lets it succeed instead of
    /// dead-ending.
    #[tokio::test]
    async fn tools_gdd_add_edge_readd_after_remove_retries_past_backward_open() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        let to = NodeIdBuilder::new(&artifact).segment("b").build();
        seed_committed_node(&server, &scope, &from, "code.Function").await;
        seed_committed_node(&server, &scope, &to, "code.Function").await;
        let add = || GraphEditAddEdgeParams {
            repo_path: repo(&dir),
            corpus: false,
            artifact_id: Some(artifact.artifact_id.to_string()),
            branch: Some(artifact.branch.to_string()),
            from: from.to_string(),
            to: to.to_string(),
            edge_family: "depends_on".into(),
            relation_kind: Some("calls".into()),
            confidence: 0.5,
            confidence_tier: None,
        };

        server.run_add_edge(add()).await.expect("first add");
        server
            .run_remove_edge(GraphEditRemoveEdgeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                from: from.to_string(),
                to: to.to_string(),
                edge_family: "depends_on".into(),
                relation_kind: Some("calls".into()),
            })
            .await
            .expect("remove");

        // Re-add: seq-1 prediction hits BackwardOpen (closed window at
        // working(1,2)); the retry lands strictly above it.
        let out = server.run_add_edge(add()).await.expect("re-add retries");
        assert!(
            out.snapshot > Snapshot::working(1, 2).unwrap().value(),
            "re-add landed past the closed window, got {}",
            out.snapshot
        );
    }

    /// AC4: `remove_edge` on a freshly-staged edge closes it (HEAD read-back
    /// empty; report `snapshot` is the close seq).
    #[tokio::test]
    async fn tools_gdd_remove_edge_closes_staged_edge() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        let to = NodeIdBuilder::new(&artifact).segment("b").build();
        seed_committed_node(&server, &scope, &from, "code.Function").await;
        seed_committed_node(&server, &scope, &to, "code.Function").await;
        server
            .run_add_edge(GraphEditAddEdgeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                from: from.to_string(),
                to: to.to_string(),
                edge_family: "contains".into(),
                relation_kind: None,
                confidence: 1.0,
                confidence_tier: Some("EXTRACTED".into()),
            })
            .await
            .expect("add");

        server
            .run_remove_edge(GraphEditRemoveEdgeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                from: from.to_string(),
                to: to.to_string(),
                edge_family: "contains".into(),
                relation_kind: None,
            })
            .await
            .expect("remove");

        let mut stream = server.storage().edges(EdgeQuery {
            scope: Some(scope.clone()),
            kinds: Vec::new(),
            from: Some(from.clone()),
            to: Some(to.clone()),
            snapshot: None,
            axes: None,
        });
        assert!(
            stream.next().await.is_none(),
            "closed edge is gone from HEAD"
        );
    }

    /// H1 (same-scope-only, AF24): an `expresses`-shape attempt whose `to`
    /// endpoint lives OUTSIDE the resolved artifact scope is a LOUD
    /// `NodeNotFound` whose `scope` NAMES the searched artifact scope — so an
    /// "exists elsewhere" (e.g. corpus) endpoint is diagnosable, never silently
    /// masqueraded as a dangling mint. Cross-scope shapes mint via concept
    /// submit, not this GDD leg.
    #[tokio::test]
    async fn tools_gdd_add_edge_cross_scope_endpoint_names_searched_scope() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        seed_committed_node(&server, &scope, &from, "code.Function").await;
        // A corpus-style target id — absent under the resolved artifact scope
        // ("exists elsewhere" per the same-scope-only constraint).
        let to = "concept/cross-domain-slug";

        let err = server
            .run_add_edge(GraphEditAddEdgeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                from: from.to_string(),
                to: to.to_string(),
                edge_family: "depends_on".into(),
                relation_kind: Some("expresses".into()),
                confidence: 0.5,
                confidence_tier: None,
            })
            .await
            .expect_err("cross-scope endpoint must fail loud");
        match err {
            GddToolError::Storage(StorageError::NodeNotFound { scope: named, .. }) => {
                assert_eq!(named, scope, "NodeNotFound must name the searched scope");
            }
            other => panic!("expected NodeNotFound naming scope, got {other}"),
        }
    }

    /// H2 (remove path): the `(edge_family, relation_kind)` tuple is gated
    /// BEFORE the storage read (single-sourced with `Edge::validate`), so an
    /// invalid tuple fails loud as the typed [`EdgeError`] — never masked as a
    /// `NotFound`. Endpoints are DELIBERATELY unseeded: were the gate after the
    /// read, these would surface `NodeNotFound` instead.
    #[tokio::test]
    async fn tools_gdd_remove_edge_invalid_tuple_typed_before_read() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        let to = NodeIdBuilder::new(&artifact).segment("b").build();
        let params = |family: &str, rk: Option<&str>| GraphEditRemoveEdgeParams {
            repo_path: repo(&dir),
            corpus: false,
            artifact_id: Some(artifact.artifact_id.to_string()),
            branch: Some(artifact.branch.to_string()),
            from: from.to_string(),
            to: to.to_string(),
            edge_family: family.into(),
            relation_kind: rk.map(str::to_string),
        };

        // contains + Some("calls") → RelationKindForbidden
        let err = server
            .run_remove_edge(params("contains", Some("calls")))
            .await
            .expect_err("contains carrying a verb rejects");
        assert!(
            matches!(
                err,
                GddToolError::Edge(EdgeError::RelationKindForbidden { .. })
            ),
            "got {err}"
        );

        // depends_on + None → RelationKindRequired
        let err = server
            .run_remove_edge(params("depends_on", None))
            .await
            .expect_err("depends_on without a verb rejects");
        assert!(
            matches!(err, GddToolError::Edge(EdgeError::RelationKindRequired)),
            "got {err}"
        );

        // depends_on + Some("") → EmptyRelationKind
        let err = server
            .run_remove_edge(params("depends_on", Some("")))
            .await
            .expect_err("depends_on with an empty verb rejects");
        assert!(
            matches!(err, GddToolError::Edge(EdgeError::EmptyRelationKind)),
            "got {err}"
        );
    }

    /// F(probe-P1): a mode-2 `remove_edge` on a COMMITTED (apply-seeded) edge is
    /// a LOUD typed `WorkingEdge{CommittedClose}` — mint-only lifecycle surfaced,
    /// never a silent close of committed truth.
    #[tokio::test]
    async fn tools_gdd_remove_edge_committed_row_typed_reject() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let from = NodeIdBuilder::new(&artifact).segment("a").build();
        let to = NodeIdBuilder::new(&artifact).segment("b").build();

        // Seed BOTH endpoints AND a committed edge in one apply (band-0 legacy
        // committed content — is_gdd_working_band treats it as committed).
        server
            .storage()
            .apply(ChangeSet {
                position: fixture_position(),
                scope: scope.clone(),
                evict_file_paths: Vec::new(),
                nodes: vec![
                    ModelNode {
                        core: NodeCore {
                            id: from.clone(),
                            scope: scope.clone(),
                            kind: "code.Function".into(),
                            name: "a".into(),
                            locator: None,
                            content: None,
                            veracity: None,
                            embedding_rejected: false,
                            external_calls: Vec::new(),
                            split_label: None,
                            structural_only: false,
                        },
                        version: SnapshotWindow::open(Snapshot::new(1)),
                        axes: fixture_axes(),
                        enrichment: None,
                    },
                    ModelNode {
                        core: NodeCore {
                            id: to.clone(),
                            scope: scope.clone(),
                            kind: "code.Function".into(),
                            name: "b".into(),
                            locator: None,
                            content: None,
                            veracity: None,
                            embedding_rejected: false,
                            external_calls: Vec::new(),
                            split_label: None,
                            structural_only: false,
                        },
                        version: SnapshotWindow::open(Snapshot::new(1)),
                        axes: fixture_axes(),
                        enrichment: None,
                    },
                ],
                edges: vec![Edge {
                    from: from.clone(),
                    to: to.clone(),
                    edge_family: EdgeFamily::DependsOn,
                    relation_kind: Some("calls".into()),
                    scope: scope.clone(),
                    algo_provenance: "seed@0".into(),
                    confidence: 0.9,
                    confidence_tier: ConfidenceTier::Extracted,
                    veracity: None,
                    span: None,
                    version: SnapshotWindow::open(Snapshot::new(1)),
                    axes: fixture_axes(),
                }],
            })
            .await
            .expect("seed committed edge");

        let err = server
            .run_remove_edge(GraphEditRemoveEdgeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                from: from.to_string(),
                to: to.to_string(),
                edge_family: "depends_on".into(),
                relation_kind: Some("calls".into()),
            })
            .await
            .expect_err("committed-edge removal must reject");
        assert!(
            matches!(
                err,
                GddToolError::WorkingEdge { ref conflict, .. }
                    if matches!(**conflict, WorkingEdgeConflict::CommittedClose { .. })
            ),
            "got {err}"
        );
    }

    /// AC5 + F: `update_metadata` on a LOCATOR-LESS node advances in place under
    /// the content-fingerprint CAS (never a region_hash unwrap panic); a SECOND
    /// update succeeds at the bumped seq (in-place, no new history row).
    #[tokio::test]
    async fn tools_gdd_update_metadata_locatorless_uses_content_fingerprint_anchor() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                segment: "meta/n".into(),
                kind: "doc.Note".into(),
                name: "old".into(),
                content: Some("v1".into()),
            })
            .await
            .expect("add");
        let id = NodeIdBuilder::new(&artifact).segment("meta/n").build();
        let upd = |name: &str, content: &str| GraphEditUpdateMetadataParams {
            repo_path: repo(&dir),
            corpus: false,
            artifact_id: Some(artifact.artifact_id.to_string()),
            branch: Some(artifact.branch.to_string()),
            node_id: id.to_string(),
            name: Some(name.to_string()),
            content: Some(content.to_string()),
        };

        server
            .run_update_metadata(upd("new", "v2"))
            .await
            .expect("first update");
        let after1 = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(after1.core.name.as_str(), "new");
        assert_eq!(after1.core.content.as_deref(), Some("v2"));
        let seq1 = after1.version.version_start;

        server
            .run_update_metadata(upd("newer", "v3"))
            .await
            .expect("second update succeeds in place");
        let after2 = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(after2.core.content.as_deref(), Some("v3"));
        assert!(
            after2.version.version_start.value() > seq1.value(),
            "in-place advance bumps the working seq"
        );
    }

    /// AC5: `update_metadata` on a LOCATED node advances under the region_hash
    /// anchor and persists the new content.
    #[tokio::test]
    async fn tools_gdd_update_metadata_located_uses_region_hash_anchor() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");
        let server = server_with(n, scope.clone(), ScopeBinding::unrestricted()).await;

        server
            .run_update_metadata(GraphEditUpdateMetadataParams {
                repo_path: dir.path().to_str().unwrap().to_string(),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                node_id: id.to_string(),
                name: None,
                content: Some("renamed doc".into()),
            })
            .await
            .expect("located update");
        let after = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(after.core.content.as_deref(), Some("renamed doc"));
        assert!(after.core.locator.is_some(), "locator preserved");
    }

    /// F: a STALE pre-update anchor (a second writer holding the pre-first-update
    /// snapshot/hash) is rejected zero-write by the substrate CAS — locking that
    /// the tool passes FRESH anchors and the substrate rejects drift.
    #[tokio::test]
    async fn tools_gdd_update_metadata_stale_anchor_rejected_zero_writes() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                segment: "meta/n".into(),
                kind: "doc.Note".into(),
                name: "old".into(),
                content: Some("v1".into()),
            })
            .await
            .expect("add");
        let id = NodeIdBuilder::new(&artifact).segment("meta/n").build();

        // Capture a STALE anchor from the pre-update state.
        let pre = server.storage().get_node(&scope, &id).await.unwrap();
        let stale_snapshot = pre.version.version_start;
        let stale_hash = pre.core.content_fingerprint();

        // Tool update advances the row (fresh anchor).
        server
            .run_update_metadata(GraphEditUpdateMetadataParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                node_id: id.to_string(),
                name: None,
                content: Some("v2".into()),
            })
            .await
            .expect("tool update");

        // A direct advance with the STALE anchor must reject with zero writes.
        let mut stale_node = pre.clone();
        stale_node.core.content = Some("v-stale".into());
        let err = server
            .storage()
            .advance_working_set(vec![WorkingSetOp::Advance(WorkingAdvance {
                node: stale_node,
                expected_snapshot: stale_snapshot,
                expected_region_hash: stale_hash,
            })])
            .await
            .expect_err("stale anchor must be rejected");
        assert!(
            matches!(
                err,
                StorageError::WorkingAdvance {
                    conflict: WorkingAdvanceConflict::ContentHash { .. }
                        | WorkingAdvanceConflict::StaleSeq { .. },
                    ..
                }
            ),
            "got {err}"
        );
        // The v2 content stands — the stale write never landed.
        let now = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(now.core.content.as_deref(), Some("v2"));
    }

    /// AC7 + F(DL-1/DL-10): every mode-2 leg REFUSES an untrusted `repo_path`
    /// before any storage write (headless agent has no TTY to self-grant).
    #[tokio::test]
    async fn tools_gdd_every_leg_refuses_untrusted_repo_before_any_write() {
        let dir = tempfile::tempdir().unwrap();
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .unwrap();
        storage.ensure_schema().await.unwrap();
        publish_fixture_base(&storage, &artifact()).await;
        // EMPTY trust store → every path resolves Unknown → refuse.
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage))
            .with_trust(empty_trust().await);
        let artifact = artifact();
        let a = artifact.artifact_id.to_string();
        let b = artifact.branch.to_string();
        let rp = repo(&dir);

        let is_untrusted =
            |e: &GddToolError| matches!(e, GddToolError::Scope(McpError::UntrustedRepo { .. }));

        let e = server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: rp.clone(),
                corpus: false,
                artifact_id: Some(a.clone()),
                branch: Some(b.clone()),
                segment: "x".into(),
                kind: "doc.Note".into(),
                name: "x".into(),
                content: None,
            })
            .await
            .expect_err("add_node refuses");
        assert!(is_untrusted(&e), "add_node: {e}");

        let e = server
            .run_add_edge(GraphEditAddEdgeParams {
                repo_path: rp.clone(),
                corpus: false,
                artifact_id: Some(a.clone()),
                branch: Some(b.clone()),
                from: "x".into(),
                to: "y".into(),
                edge_family: "depends_on".into(),
                relation_kind: Some("calls".into()),
                confidence: 0.5,
                confidence_tier: None,
            })
            .await
            .expect_err("add_edge refuses");
        assert!(is_untrusted(&e), "add_edge: {e}");

        let e = server
            .run_remove_edge(GraphEditRemoveEdgeParams {
                repo_path: rp.clone(),
                corpus: false,
                artifact_id: Some(a.clone()),
                branch: Some(b.clone()),
                from: "x".into(),
                to: "y".into(),
                edge_family: "depends_on".into(),
                relation_kind: Some("calls".into()),
            })
            .await
            .expect_err("remove_edge refuses");
        assert!(is_untrusted(&e), "remove_edge: {e}");

        let e = server
            .run_update_metadata(GraphEditUpdateMetadataParams {
                repo_path: rp.clone(),
                corpus: false,
                artifact_id: Some(a.clone()),
                branch: Some(b.clone()),
                node_id: "x".into(),
                name: Some("x".into()),
                content: None,
            })
            .await
            .expect_err("update_metadata refuses");
        assert!(is_untrusted(&e), "update_metadata: {e}");
    }

    /// AC8 + F(CORPUS-ADV / U2 drift): `corpus:true` rides the U2 sentinel
    /// artifact (never a literal Scope::Corpus at the working band; never a
    /// hardcoded segment), and `corpus:true` + an explicit artifact_id is a LOUD
    /// typed reject.
    #[tokio::test]
    async fn tools_gdd_corpus_flag_rides_sentinel_artifact() {
        let (server, dir) = mode2_server().await;

        let out = server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: repo(&dir),
                corpus: true,
                artifact_id: None,
                branch: None,
                segment: "concept/x".into(),
                kind: "concept.Concept".into(),
                name: "x".into(),
                content: Some("summary".into()),
            })
            .await
            .expect("corpus add_node");

        let sentinel = corpus_concept_namespace();
        let scope = Scope::Artifact(sentinel.clone());
        let id = NodeIdBuilder::new(&sentinel).segment("concept/x").build();
        let node = server.storage().get_node(&scope, &id).await.unwrap();
        assert_eq!(out.node_id, id.to_string());
        match &node.core.scope {
            Scope::Artifact(a) => assert_eq!(a.artifact_id, sentinel.artifact_id),
            other => panic!("expected sentinel artifact scope, got {other:?}"),
        }

        // corpus:true + explicit artifact_id ⇒ typed conflict, no silent
        // precedence.
        let err = server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: repo(&dir),
                corpus: true,
                artifact_id: Some("github.com/x/y".into()),
                branch: Some("main".into()),
                segment: "concept/z".into(),
                kind: "concept.Concept".into(),
                name: "z".into(),
                content: None,
            })
            .await
            .expect_err("corpus + artifact_id must conflict");
        assert!(
            matches!(err, GddToolError::CorpusScopeConflict),
            "got {err}"
        );
    }

    /// F: `update_metadata` with neither name nor content is a typed
    /// EmptyMetadataUpdate reject, never a silent no-op.
    #[tokio::test]
    async fn tools_gdd_update_metadata_empty_is_typed_reject() {
        let (server, dir) = mode2_server().await;
        let artifact = artifact();
        let err = server
            .run_update_metadata(GraphEditUpdateMetadataParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(artifact.artifact_id.to_string()),
                branch: Some(artifact.branch.to_string()),
                node_id: "meta/x".into(),
                name: None,
                content: None,
            })
            .await
            .expect_err("empty update must reject");
        assert!(
            matches!(err, GddToolError::EmptyMetadataUpdate),
            "got {err}"
        );
    }

    // ---- D4b: authority-bind WRITE gate across all 8 GDD write legs ----

    use crate::authority::{AuthorityBinding, VersionPin};

    /// A fixed shadow/session identity a bound WgS spawn pins — the presence of
    /// which the gate REQUIRES (DL-82) but whose value threads to no output slot
    /// yet.
    fn shadow() -> ShadowSessionIdentity {
        ShadowSessionIdentity {
            session_id: Some("sess-1".into()),
            shadow_id: None,
        }
    }

    /// A server whose `ScopeBinding` is AUTHORITY-BOUND to `pinned`
    /// (artifact+branch) with optional shadow `identity`, over a fresh in-memory
    /// SQLite store + the trusted-temp gate. Mirrors `mode2_server` but adds the D4b
    /// authority pin the gate enforces.
    async fn bound_server(
        pinned: &ArtifactRef,
        identity: Option<ShadowSessionIdentity>,
    ) -> (HyllaServer, tempfile::TempDir) {
        let dir = tempfile::tempdir().unwrap();
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("schema");
        publish_fixture_base(&storage, pinned).await;
        let binding = ScopeBinding::unrestricted().with_authority(Some(AuthorityBinding {
            artifact: pinned.clone(),
            version_pin: VersionPin::Latest,
            version_range: None,
            identity,
        }));
        let server = HyllaServer::new(binding, Arc::new(storage)).with_trust(temp_trust().await);
        (server, dir)
    }

    /// Drives GDD write leg `leg` against `target` on `server`, discarding the
    /// typed output — so every leg is exercised through ONE call site. Reject
    /// scenarios fire at the D4b gate (leg entry) BEFORE any endpoint/node
    /// grounding, so no on-disk file or seeded row is required. S5: `leg` is an
    /// enum-derived [`GddWriteLeg`] dispatched via a NO-WILDCARD match — a new leg
    /// variant fails THIS match to compile, forcing the author to wire the leg
    /// (and its `enforce_write_binding` gate) into the matrix before shipping.
    async fn drive_leg(
        server: &HyllaServer,
        target: &ArtifactRef,
        dir: &tempfile::TempDir,
        leg: GddWriteLeg,
    ) -> Result<(), GddToolError> {
        let scope = Scope::Artifact(target.clone());
        let repo_path = repo(dir);
        let file = "f.go".to_string();
        let aid = || Some(target.artifact_id.to_string());
        let br = || Some(target.branch.to_string());
        match leg {
            GddWriteLeg::File(GraphEditLegTag::EditRegion) => server
                .run_edit_region(scope, "seg".into(), "x".into())
                .await
                .map(|_| ()),
            GddWriteLeg::File(GraphEditLegTag::CreateFile) => server
                .run_create_file(scope, target.clone(), file, "body".into())
                .await
                .map(|_| ()),
            GddWriteLeg::File(GraphEditLegTag::DeleteFile) => server
                .run_delete_file(scope, file, RAW_HASH.into())
                .await
                .map(|_| ()),
            GddWriteLeg::File(GraphEditLegTag::MoveFile) => server
                .run_move_file(
                    scope,
                    target.clone(),
                    file.clone(),
                    format!("{file}.moved"),
                    RAW_HASH.into(),
                )
                .await
                .map(|_| ()),
            GddWriteLeg::Meta(GraphMetaLegTag::AddNode) => server
                .run_add_node(GraphEditAddNodeParams {
                    repo_path,
                    corpus: false,
                    artifact_id: aid(),
                    branch: br(),
                    segment: "meta/n".into(),
                    kind: "doc.Note".into(),
                    name: "n".into(),
                    content: None,
                })
                .await
                .map(|_| ()),
            GddWriteLeg::Meta(GraphMetaLegTag::AddEdge) => server
                .run_add_edge(GraphEditAddEdgeParams {
                    repo_path,
                    corpus: false,
                    artifact_id: aid(),
                    branch: br(),
                    from: "a".into(),
                    to: "b".into(),
                    edge_family: "depends_on".into(),
                    relation_kind: Some("calls".into()),
                    confidence: 0.5,
                    confidence_tier: None,
                })
                .await
                .map(|_| ()),
            GddWriteLeg::Meta(GraphMetaLegTag::RemoveEdge) => server
                .run_remove_edge(GraphEditRemoveEdgeParams {
                    repo_path,
                    corpus: false,
                    artifact_id: aid(),
                    branch: br(),
                    from: "a".into(),
                    to: "b".into(),
                    edge_family: "depends_on".into(),
                    relation_kind: Some("calls".into()),
                })
                .await
                .map(|_| ()),
            GddWriteLeg::Meta(GraphMetaLegTag::UpdateMetadata) => server
                .run_update_metadata(GraphEditUpdateMetadataParams {
                    repo_path,
                    corpus: false,
                    artifact_id: aid(),
                    branch: br(),
                    node_id: "meta/n".into(),
                    name: Some("x".into()),
                    content: None,
                })
                .await
                .map(|_| ()),
            GddWriteLeg::Commit => server
                .run_gdd_commit(GddCommitParams {
                    publication_position: publication_params(),
                    repo_path,
                    artifact_id: target.artifact_id.to_string(),
                    branch: target.branch.to_string(),
                    message: "m".into(),
                    allow_dirty: false,
                })
                .await
                .map(|_| ()),
        }
    }

    /// True iff `scope` holds NO open node rows — the refusal-before-mutation
    /// witness (a gate reject must not have staged a graph row).
    async fn scope_is_empty(server: &HyllaServer, scope: &Scope) -> bool {
        let mut rows = server.storage().nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        });
        rows.next().await.is_none()
    }

    /// MATRIX: a BOUND spawn writing to a DIFFERENT `artifact_id` is refused
    /// [`McpError::ArtifactOutOfScope`], and to the SAME artifact on a DIFFERENT
    /// `branch` is refused [`McpError::BranchMismatch`], on EVERY one of the 8
    /// write legs — and the reject fires BEFORE any mutation (no file on disk,
    /// no graph row).
    #[tokio::test]
    async fn tools_gdd_gated_write_leg_matrix_rejects_out_of_artifact_and_branch() {
        let target = artifact();
        let scope = Scope::Artifact(target.clone());
        let other_id = ArtifactRef::new("github.com/evil/other", "main").unwrap();
        let other_branch = ArtifactRef::new(target.artifact_id.as_str(), "feature").unwrap();

        for leg in GddWriteLeg::all() {
            let tag = leg.wire_tag();
            // (1) bound to another artifact_id → ArtifactOutOfScope.
            let (server, dir) = bound_server(&other_id, Some(shadow())).await;
            let err = drive_leg(&server, &target, &dir, leg).await.unwrap_err();
            assert!(
                matches!(
                    err,
                    GddToolError::Scope(McpError::ArtifactOutOfScope { .. })
                ),
                "leg {tag}: expected ArtifactOutOfScope, got {err}"
            );
            // Refusal BEFORE any mutation: no file landed, no graph row staged.
            assert!(
                !dir.path().join("f.go").exists(),
                "leg {tag}: no file may be written on an authority reject"
            );
            assert!(
                scope_is_empty(&server, &scope).await,
                "leg {tag}: no graph row may be staged on an authority reject"
            );

            // (2) same artifact_id, different branch → BranchMismatch.
            let (server2, dir2) = bound_server(&other_branch, Some(shadow())).await;
            let err2 = drive_leg(&server2, &target, &dir2, leg).await.unwrap_err();
            assert!(
                matches!(err2, GddToolError::Scope(McpError::BranchMismatch { .. })),
                "leg {tag}: expected BranchMismatch, got {err2}"
            );
            assert!(
                scope_is_empty(&server2, &scope).await,
                "leg {tag}: branch reject must stage no row"
            );
        }
    }

    /// S5 gate-lock parity: the enum-DERIVED gated-write set matches the wire
    /// `leg` discriminants exactly (all 8, no dupes), and [`GraphEditLeg::tag`]
    /// maps each FILE variant to the SAME wire tag serde emits — so a `wire_tag`
    /// typo or a mis-tagged bridge fails HERE, not silently. The compile-time half
    /// (a new leg forcing a `drive_leg`/`tag` arm) is enforced by the no-wildcard
    /// matches; this locks the string values those arms carry.
    #[test]
    fn tools_gdd_gated_write_leg_set_matches_wire_tags() {
        let tags: Vec<&str> = GddWriteLeg::all().map(|l| l.wire_tag()).collect();
        assert_eq!(
            tags,
            [
                "edit_region",
                "create_file",
                "delete_file",
                "move_file",
                "add_node",
                "add_edge",
                "remove_edge",
                "update_metadata",
                "gdd_commit",
            ],
            "enum-derived gated-write set drifted from the wire leg discriminants"
        );

        // Bridge parity: each GraphEditLeg variant's tag() emits the SAME string
        // serde tags it with (`#[serde(tag = \"leg\")]`).
        for (leg, want) in [
            (
                GraphEditLeg::EditRegion {
                    node_id: String::new(),
                    new_text: String::new(),
                },
                "edit_region",
            ),
            (
                GraphEditLeg::CreateFile {
                    path: String::new(),
                    content: String::new(),
                },
                "create_file",
            ),
            (
                GraphEditLeg::DeleteFile {
                    path: String::new(),
                    expected_raw_hash: String::new(),
                },
                "delete_file",
            ),
            (
                GraphEditLeg::MoveFile {
                    from: String::new(),
                    to: String::new(),
                    expected_raw_hash: String::new(),
                },
                "move_file",
            ),
        ] {
            assert_eq!(leg.tag().wire_tag(), want, "GraphEditLeg::tag drifted");
        }
    }

    /// MATRIX: a BOUND spawn matching artifact+branch but carrying NO fixed
    /// shadow identity is refused [`McpError::WriteIdentityRequired`] (DL-82
    /// presence-gate) on EVERY one of the 8 write legs — a bound write has
    /// nowhere legitimate to land without its pinned identity.
    #[tokio::test]
    async fn tools_gdd_gated_write_leg_matrix_requires_identity_when_bound() {
        let target = artifact();
        let scope = Scope::Artifact(target.clone());
        for leg in GddWriteLeg::all() {
            let tag = leg.wire_tag();
            let (server, dir) = bound_server(&target, None).await;
            let err = drive_leg(&server, &target, &dir, leg).await.unwrap_err();
            assert!(
                matches!(err, GddToolError::Scope(McpError::WriteIdentityRequired)),
                "leg {tag}: expected WriteIdentityRequired, got {err}"
            );
            // Zero-mutation witness (F2): the identity-required reject fires at the
            // gate BEFORE any disk/graph write, so no file lands and no row stages.
            assert!(
                !dir.path().join("f.go").exists(),
                "leg {tag}: identity reject must write no file"
            );
            assert!(
                scope_is_empty(&server, &scope).await,
                "leg {tag}: identity reject must stage no graph row"
            );
        }
    }

    /// A BOUND spawn writing to its OWN pinned target WITH a fixed identity
    /// SUCCEEDS: the graph-only `add_node` leg lands a working-band row, proving
    /// the gate passes the legitimate pinned write through (not a blanket deny).
    #[tokio::test]
    async fn tools_gdd_bound_own_target_add_node_succeeds_into_working_band() {
        let target = artifact();
        let scope = Scope::Artifact(target.clone());
        let (server, dir) = bound_server(&target, Some(shadow())).await;

        let out = server
            .run_add_node(GraphEditAddNodeParams {
                repo_path: repo(&dir),
                corpus: false,
                artifact_id: Some(target.artifact_id.to_string()),
                branch: Some(target.branch.to_string()),
                segment: "meta/ok".into(),
                kind: "doc.Note".into(),
                name: "n".into(),
                content: Some("body".into()),
            })
            .await
            .expect("bound own-target add_node must succeed");
        assert_eq!(out.snapshot, Snapshot::working(1, 1).unwrap().value());

        let id = NodeIdBuilder::new(&target).segment("meta/ok").build();
        let node = server.storage().get_node(&scope, &id).await.unwrap();
        assert!(
            node.version.version_start.is_working(),
            "bound own-target write lands in the working band"
        );
    }

    /// A BOUND spawn writing to its OWN pinned target WITH a fixed identity
    /// SUCCEEDS on a FILE leg too: `create_file` lands bytes on disk and mints
    /// the whole-file node — the authority gate is transparent to a legitimate
    /// pinned write.
    #[tokio::test]
    async fn tools_gdd_bound_own_target_create_file_succeeds() {
        let target = artifact();
        let scope = Scope::Artifact(target.clone());
        let (server, dir) = bound_server(&target, Some(shadow())).await;
        record_root(&server, &target, dir.path()).await;

        server
            .run_create_file(scope, target.clone(), "new.go".into(), SRC.into())
            .await
            .expect("bound own-target create_file must succeed");
        assert_eq!(
            std::fs::read_to_string(dir.path().join("new.go")).unwrap(),
            SRC,
            "bound own-target create landed bytes on disk"
        );
    }

    // ---- D-INT: D4 (authority/trust) + D5 (commit/time-travel) session leg ----

    /// Drains a TIME-TRAVEL node read `as_of snap` ([`SnapshotPredicate::At`])
    /// and returns the row for `id` — the witness that a committed band stays
    /// resolvable after a LATER commit closed its window. Panics if absent at
    /// `snap` (an unresolvable historical band = the regression this guards).
    async fn read_node_at(
        server: &HyllaServer,
        scope: &Scope,
        id: &NodeId,
        snap: Snapshot,
    ) -> ModelNode {
        let mut rows = server.storage().nodes(NodeQuery {
            scope: Some(scope.clone()),
            snapshot: Some(SnapshotPredicate::at(snap)),
            ..Default::default()
        });
        while let Some(row) = rows.next().await {
            let n = row.expect("node row");
            if n.core.id == *id {
                return n;
            }
        }
        panic!("node absent at {snap:?}");
    }

    /// The region_hash of `id` `as_of snap` — the per-band content fingerprint
    /// two committed bands must NOT share (distinct edits) yet each preserve.
    async fn region_at(server: &HyllaServer, scope: &Scope, id: &NodeId, snap: Snapshot) -> String {
        read_node_at(server, scope, id, snap)
            .await
            .core
            .locator
            .expect("edited node carries a locator")
            .region_hash
            .as_str()
            .to_string()
    }

    /// D-INT: ONE session-lifecycle integration crossing D4 (write-AUTHORITY
    /// binding + TRUSTED-target gate) and D5 (`hylla_gdd_commit` promote +
    /// hash->ordinal + time-travel). A BOUND spawn — authority-pinned to its
    /// artifact, carrying a fixed identity, over a trusted real git worktree —
    /// (1) edits → `working(1, 1)`; (2) MID-SESSION refuses every off-authority
    /// write as a TYPED zero-mutation reject that never perturbs the live
    /// working row: a cross-artifact target ([`McpError::ArtifactOutOfScope`]),
    /// a hollow-identity bound spawn ([`McpError::WriteIdentityRequired`],
    /// DL-82), and an untrusted repo ([`McpError::UntrustedRepo`]); (3) commits
    /// → `committed(2)`, the hash records into the write-once mapping and git
    /// HEAD carries OUR explicit signature; (4) a SECOND session mints
    /// `working(2, 1)` with NO [`SessionBandMismatch`] (DL-79 head-band unify —
    /// pre-fix this bricked); (5) commits → `committed(3)`; (6) BOTH committed
    /// bands stay `as_of`-resolvable with DISTINCT region content. Locks the
    /// D4+D5 seam as one flow — authority gate, trust gate, promote, band-unify,
    /// and time-travel never interfere, and zero `SessionBandMismatch` surfaces
    /// anywhere.
    #[tokio::test]
    async fn tools_gdd_dint_bound_session_commit_refuse_and_timetravel() {
        let dir = tempfile::tempdir().unwrap();
        init_git_repo_on_main(dir.path());
        let path = dir.path().join("main.go");
        std::fs::write(&path, SRC).unwrap();
        let path_str = path.to_str().unwrap().to_string();

        let artifact = artifact();
        let scope = Scope::Artifact(artifact.clone());
        let id = NodeIdBuilder::new(&artifact).segment("main.go/a").build();
        let n = node(id.clone(), scope.clone(), &path_str, "code.Function");

        // BOUND spawn: authority-pinned to `artifact` + a fixed shadow identity,
        // over the trusted-temp gate (`server_with`) + OUR commit signature.
        let binding = ScopeBinding::unrestricted().with_authority(Some(AuthorityBinding {
            artifact: artifact.clone(),
            version_pin: VersionPin::Latest,
            version_range: None,
            identity: Some(shadow()),
        }));
        let git = born_fixture_git(dir.path(), &["main.go"]);
        let server = server_with_base(n, scope.clone(), binding, git)
            .await
            .with_commit_identity(commit_identity());
        record_root(&server, &artifact, dir.path()).await;

        // (1) Session 1: first edit → working(1, 1).
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return }".into(),
                },
            ))
            .await
            .expect("session-1 edit");
        assert_eq!(
            server
                .storage()
                .get_node(&scope, &id)
                .await
                .unwrap()
                .version
                .version_start,
            Snapshot::working(1, 1).unwrap(),
            "first edit opens the session working band"
        );

        // (2) MID-SESSION REFUSALS — each a typed zero-mutation reject.
        // (a) cross-artifact write on the bound server → ArtifactOutOfScope.
        let other = ArtifactRef::new("github.com/evil/other", "main").unwrap();
        let err = server
            .run_graph_edit(params(
                &other,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { hijack }".into(),
                },
            ))
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                GddToolError::Scope(McpError::ArtifactOutOfScope { .. })
            ),
            "cross-artifact write refused, got {err}"
        );

        // (b) hollow identity: a bound spawn with NO fixed identity, sharing the
        // SAME storage so the live working row is in play → WriteIdentityRequired.
        let hollow = HyllaServer::new(
            ScopeBinding::unrestricted().with_authority(Some(AuthorityBinding {
                artifact: artifact.clone(),
                version_pin: VersionPin::Latest,
                version_range: None,
                identity: None,
            })),
            server.storage_arc(),
        )
        .with_trust(temp_trust().await)
        .with_commit_identity(commit_identity());
        let err = hollow
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { hollow }".into(),
                },
            ))
            .await
            .unwrap_err();
        assert!(
            matches!(err, GddToolError::Scope(McpError::WriteIdentityRequired)),
            "hollow-identity bound write refused, got {err}"
        );

        // (c) untrusted target: an EMPTY-trust server (every path Unknown) sharing
        // storage commits → UntrustedRepo, before any promote.
        let untrusted = HyllaServer::new(ScopeBinding::unrestricted(), server.storage_arc())
            .with_trust(empty_trust().await)
            .with_commit_identity(commit_identity());
        let err = untrusted
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .unwrap_err();
        assert!(
            matches!(
                err,
                GddToolError::Scope(McpError::UntrustedRepo {
                    reason: Untrusted::Asked,
                    ..
                })
            ),
            "untrusted commit refused, got {err}"
        );

        // Zero-mutation witness across ALL three refusals: the live row is still
        // working(1, 1) and nothing was promoted.
        assert_eq!(
            server
                .storage()
                .get_node(&scope, &id)
                .await
                .unwrap()
                .version
                .version_start,
            Snapshot::working(1, 1).unwrap(),
            "refusals never perturbed the session row"
        );
        assert!(
            server
                .storage()
                .snapshot_versions(&artifact)
                .await
                .unwrap()
                .iter()
                .map(|m| m.snapshot)
                .collect::<Vec<_>>()
                == vec![Snapshot::committed(1).unwrap()],
            "refusals preserve only the published baseline"
        );
        // Exact git-state equality catches a commit landed before a refusal.
        // A graph-only witness would miss that outward mutation.
        assert!(
            fixture_head_unchanged(&server, &artifact, &repo(&dir)).await,
            "no refusal changed the published git baseline"
        );

        // (3) COMMIT 1 → committed(2); hash recorded; git HEAD carries OUR sig.
        let out1 = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("session-1 commit");
        assert_eq!(out1.ordinal, 2, "working band 1 promotes to committed(2)");
        assert_eq!(
            out1.committed_snapshot,
            Snapshot::committed(2).unwrap().value()
        );
        assert!(
            out1.commit.as_deref().is_some_and(|h| !h.is_empty()),
            "a real commit hash"
        );
        let maps = server.storage().snapshot_versions(&artifact).await.unwrap();
        assert_eq!(
            maps.iter()
                .find(|m| m.snapshot == Snapshot::committed(2).unwrap())
                .and_then(|m| m.git_hash.as_deref()),
            out1.commit.as_deref(),
            "the promote recorded the git hash at committed(2)"
        );
        let head_author = gix::open(dir.path())
            .unwrap()
            .head_commit()
            .unwrap()
            .author()
            .unwrap()
            .name
            .to_string();
        assert_eq!(head_author, "Hylla Test", "OUR signature, not gitconfig");
        let r1 = region_at(&server, &scope, &id, Snapshot::committed(2).unwrap()).await;

        // (4) SECOND session: mints working(2, 1) — NO SessionBandMismatch (DL-79
        // head-band unify; pre-fix predicted the retired band and bricked).
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::EditRegion {
                    node_id: id.to_string(),
                    new_text: "func a() { return 42 }".into(),
                },
            ))
            .await
            .expect("session-2 edit must not brick on SessionBandMismatch");
        assert_eq!(
            server
                .storage()
                .get_node(&scope, &id)
                .await
                .unwrap()
                .version
                .version_start,
            Snapshot::working(2, 1).unwrap(),
            "post-promote edit mints the CURRENT band, never the retired one"
        );

        // (4b) A BOUND CREATE leg crosses the SAME session into promote (spec §0a
        // item 3 "graph_edit create+edit→hylla_gdd_commit"): the authority-pinned
        // server creates helper.go, minting a fresh whole-file working node that
        // the SAME commit-2 promotes — the bound-create×promote seam, untested
        // where create+commit only ran UNBOUND.
        let helper_path = "helper.go".to_string();
        server
            .run_graph_edit(params(
                &artifact,
                GraphEditLeg::CreateFile {
                    path: helper_path.clone(),
                    content: "package main\n\nfunc helper() {}\n".into(),
                },
            ))
            .await
            .expect("bound create_file in session 2");
        let helper_id = NodeIdBuilder::new(&artifact)
            .segment(helper_path.as_str())
            .build();

        // (5) COMMIT 2 → committed(3), a fresh child commit.
        let out2 = server
            .run_gdd_commit(commit_params(&artifact, &repo(&dir)))
            .await
            .expect("session-2 commit");
        assert_eq!(
            out2.ordinal, 3,
            "second session advances head to committed(3)"
        );
        assert_ne!(out2.commit, out1.commit, "a fresh child commit");
        assert!(out2.commit.is_some(), "file-backed session-2 commit hash");
        // Commit 2's hash records at committed(3) too — the write-once mapping is
        // asserted for BOTH bands. A `None`/stale-out1-hash regression at
        // committed(3) would otherwise pass (and corrupt NoOpSession discrimination,
        // which keys off the recorded-hash lookup).
        let maps2 = server.storage().snapshot_versions(&artifact).await.unwrap();
        assert_eq!(
            maps2
                .iter()
                .find(|m| m.snapshot == Snapshot::committed(3).unwrap())
                .and_then(|m| m.git_hash.as_deref()),
            out2.commit.as_deref(),
            "the promote recorded the git hash at committed(3)"
        );
        // git HEAD IS commit 2, a real CHILD of commit 1 (first-parent CAS, never
        // an orphan/parentless drift) — makes the "fresh child commit" claim
        // self-evidencing instead of resting on hash inequality alone.
        let grepo2 = gix::open(dir.path()).unwrap();
        let head2 = grepo2.head_commit().unwrap();
        assert_eq!(
            Some(head2.id().to_string()),
            out2.commit,
            "HEAD advanced to commit 2"
        );
        assert_eq!(
            Some(
                head2
                    .parent_ids()
                    .next()
                    .expect("commit 2 has a parent")
                    .to_string()
            ),
            out1.commit,
            "commit 2 is a child of commit 1"
        );

        // (6) TIME-TRAVEL: both committed bands stay resolvable + carry DISTINCT
        // edited regions — committed(2) intact after committed(3) closed it.
        let r1_again = region_at(&server, &scope, &id, Snapshot::committed(2).unwrap()).await;
        let r2 = region_at(&server, &scope, &id, Snapshot::committed(3).unwrap()).await;
        assert_eq!(
            r1_again, r1,
            "committed(2) region intact after a later commit closed its window"
        );
        assert_ne!(
            r1, r2,
            "committed(2) and committed(3) carry distinct edited regions"
        );
        assert!(
            !r1.is_empty() && !r2.is_empty(),
            "both committed bands carry a real region hash"
        );

        // (7) BOUND-AUTHORITY time-travel READ through the REAL read-tool body
        // (`run_node_full` → resolve_authority pin ceiling + pinned read_node_at),
        // NOT raw `storage().nodes()`: a pinned-read filter regression (wrong band
        // returned, or the bound ceiling ignored) is INVISIBLE to the raw-storage
        // witnesses above but caught here. committed(2) still resolves AFTER
        // committed(3) closed its window; each pin returns ITS OWN band.
        let bound_read_params = |node: &str, snap: Snapshot| crate::tools::read::NodeFullParams {
            id: node.to_string(),
            artifact_id: artifact.artifact_id.to_string(),
            branch: artifact.branch.to_string(),
            version_pin: Some(format!("snapshot:{}", snap.value())),
            version_range: None,
        };
        let at2 = server
            .run_node_full(bound_read_params(
                &id.to_string(),
                Snapshot::committed(2).unwrap(),
            ))
            .await
            .expect("bound pinned read at committed(2)");
        assert_eq!(at2.version_start, Snapshot::committed(2).unwrap().value());
        assert_eq!(
            at2.version_end,
            Some(Snapshot::committed(3).unwrap().value()),
            "committed(2)'s window closed at committed(3)"
        );
        let at3 = server
            .run_node_full(bound_read_params(
                &id.to_string(),
                Snapshot::committed(3).unwrap(),
            ))
            .await
            .expect("bound pinned read at committed(3)");
        assert_eq!(at3.version_start, Snapshot::committed(3).unwrap().value());
        assert_eq!(at3.version_end, None, "committed(3) is HEAD-open");

        // The BOUND-CREATED helper node promoted into committed(3) and is readable
        // through the same authority-pinned surface — the bound-create×promote
        // seam, witnessed end-to-end.
        let helper_at3 = server
            .run_node_full(bound_read_params(
                &helper_id.to_string(),
                Snapshot::committed(3).unwrap(),
            ))
            .await
            .expect("bound read of the created node at committed(3)");
        assert_eq!(
            helper_at3.version_start,
            Snapshot::committed(3).unwrap().value(),
            "the bound-created node promoted into committed(3)"
        );
    }

    // ---- DL-86 U3: ReservationGuard cancellation drop-guard ----
    //
    // COVERAGE NOTE (findings 2/7): these tests construct + Drop a real
    // `ReservationGuard` over a REAL settings.db-backed `TrustGate` on a
    // hand-acquired reserve, exercising the EXACT terminal logic an rmcp future
    // abort triggers — the guard's `Drop` IS the abort mechanism, so the Drop
    // paths (pre-mutation release / post-durable settle / disarm no-op /
    // multi-reserve / no-runtime) are the faithful coverage of the cancellation
    // class. A full end-to-end `JoinHandle::abort` of a live `run_*` leg is NOT
    // added: on the local SQLite adapter every in-leg await is sync-in-poll (never
    // parks), so `abort()` cannot deterministically land at a chosen hold-point —
    // it either drops the future before the pin is taken (no-op) or after the leg
    // completes (nothing to abort). A deterministic leg-abort test needs a
    // production hold-point seam (test-only await injection), which would pollute
    // the leg hot path; it is deferred with the reserve-window redesign (AF
    // DropGuard-4). The arming/mark_landed placement the leg wiring adds is
    // covered structurally instead: mark_landed now precedes every durable await
    // (finding 5), asserted by the compile-time ordering in each leg body.

    /// `(reserve_refs, bound_durable, artifact_id)` for the canonical trusted
    /// `root`, read from the real settings.db.
    async fn reserve_state(db: &SettingsDb, root: &Utf8Path) -> (i64, bool, Option<String>) {
        let listing = db.trust_list(None).await.expect("trust_list");
        let row = listing
            .items
            .iter()
            .find(|p| p.path == root)
            .expect("trusted row present");
        (row.reserve_refs, row.bound_durable, row.artifact_id.clone())
    }

    /// Cleanup runs asynchronously and can expose an intermediate refcount, so
    /// completion must include the binding state, not only the count.
    async fn await_reserve_state(
        db: &SettingsDb,
        root: &Utf8Path,
        pred: impl Fn(i64, bool, Option<&str>) -> bool,
    ) -> (i64, bool, Option<String>) {
        for _ in 0..200 {
            let s = reserve_state(db, root).await;
            if pred(s.0, s.1, s.2.as_deref()) {
                return s;
            }
            tokio::time::sleep(std::time::Duration::from_millis(5)).await;
        }
        reserve_state(db, root).await
    }

    /// A real settings.db with a canonical trusted `root` ALREADY acquired
    /// (`reserve_refs = 1`, TOFU-bound to `art`). Returns a db observer handle
    /// plus a gate CLONE over the SAME (Arc-backed) connection, the canonical
    /// root, and the artifact.
    async fn acquired_root(art: &str) -> (SettingsDb, TrustGate, Utf8PathBuf, ArtifactRef) {
        let dir = tempfile::tempdir().expect("tmp");
        let canon = Utf8PathBuf::from_path_buf(std::fs::canonicalize(dir.path()).unwrap()).unwrap();
        let db = SettingsDb::open_in_memory().await.expect("settings db");
        db.trust_set(&canon, TrustKind::Dir, TrustDecision::Trusted)
            .await
            .unwrap();
        db.trust_acquire_first_write(&canon, art).await.unwrap();
        let gate = TrustGate::new(db.clone());
        // `dir` may drop: the trust rows live in the in-memory db and the
        // release/settle paths key on the path STRING (no filesystem access).
        (db, gate, canon, ArtifactRef::new(art, "main").unwrap())
    }

    /// Abort BEFORE any durable mutation (`landed` unset): the guard's Drop
    /// RELEASES the held reserve — `reserve_refs` returns to 0 and the
    /// non-durable root unbinds, exactly as a pre-mutation settle would. Proves
    /// an rmcp future abort in the reserve->settle window never leaks a pin.
    #[tokio::test]
    async fn reservation_guard_abort_pre_mutation_releases() {
        let (db, gate, root, artifact) = acquired_root("github.com/me/A").await;
        assert_eq!(reserve_state(&db, &root).await.0, 1, "acquired refs=1");
        {
            let _guard = ReservationGuard::new(
                Some(gate),
                artifact,
                vec![TofuReservation::Held(root.clone())],
            );
            // No mark_landed, no disarm — the pure cancellation path.
        } // Drop spawns the release.
        let (refs, durable, bound) = await_reserve_state(&db, &root, |r, durable, bound| {
            r == 0 && !durable && bound.is_none()
        })
        .await;
        assert_eq!(refs, 0, "abort released the pin");
        assert!(!durable, "released, not durable");
        assert_eq!(bound, None, "non-durable release unbound the root");
    }

    /// Abort AFTER a durable mutation (`landed` set): the guard's Drop PROMOTES
    /// the held reserve — `bound_durable` becomes true, `reserve_refs` returns to
    /// 0, and the binding is RETAINED. A landed edit's pin is never handed to a
    /// rival.
    #[tokio::test]
    async fn reservation_guard_abort_post_durable_settles() {
        let (db, gate, root, artifact) = acquired_root("github.com/me/A").await;
        {
            let guard = ReservationGuard::new(
                Some(gate),
                artifact,
                vec![TofuReservation::Held(root.clone())],
            );
            guard.mark_landed();
        }
        let (refs, durable, bound) = await_reserve_state(&db, &root, |r, d, _| r == 0 && d).await;
        assert!(durable, "landed abort promoted the pin to durable");
        assert_eq!(refs, 0, "in-flight ref consumed");
        assert_eq!(
            bound.as_deref(),
            Some("github.com/me/A"),
            "binding retained"
        );
    }

    /// A DISARMED guard (the normal settle owns the terminal decision) does
    /// NOTHING on Drop: the ref is left exactly as the settle left it (here still
    /// 1, untouched), never a double release/settle.
    #[tokio::test]
    async fn reservation_guard_disarm_is_noop() {
        let (db, gate, root, artifact) = acquired_root("github.com/me/A").await;
        {
            let guard = ReservationGuard::new(
                Some(gate),
                artifact,
                vec![TofuReservation::Held(root.clone())],
            );
            guard.mark_landed();
            guard.disarm();
        }
        // Let any (erroneously) spawned task run, then assert the ref is untouched.
        tokio::time::sleep(std::time::Duration::from_millis(30)).await;
        let (refs, durable, _) = reserve_state(&db, &root).await;
        assert_eq!(refs, 1, "disarmed guard left the ref untouched");
        assert!(!durable, "disarmed guard performed no settle");
    }

    /// A MULTI-reservation leg (`move_file` / `update_metadata`) wraps BOTH pins
    /// in ONE guard: an abort releases EVERY held reserve, not just the first
    /// (sol r3 finding 6's settle loop, now on the cancellation path too).
    #[tokio::test]
    async fn reservation_guard_abort_releases_all_reservations() {
        let (db, gate, root_a, artifact) = acquired_root("github.com/me/A").await;
        let dir_b = tempfile::tempdir().unwrap();
        let root_b =
            Utf8PathBuf::from_path_buf(std::fs::canonicalize(dir_b.path()).unwrap()).unwrap();
        db.trust_set(&root_b, TrustKind::Dir, TrustDecision::Trusted)
            .await
            .unwrap();
        db.trust_acquire_first_write(&root_b, "github.com/me/A")
            .await
            .unwrap();
        assert_eq!(
            reserve_state(&db, &root_b).await.0,
            1,
            "second root acquired"
        );
        {
            let _guard = ReservationGuard::new(
                Some(gate),
                artifact,
                vec![
                    TofuReservation::Held(root_a.clone()),
                    TofuReservation::Held(root_b.clone()),
                ],
            );
        }
        let a = await_reserve_state(&db, &root_a, |r, durable, bound| {
            r == 0 && !durable && bound.is_none()
        })
        .await;
        let b = await_reserve_state(&db, &root_b, |r, durable, bound| {
            r == 0 && !durable && bound.is_none()
        })
        .await;
        assert_eq!(a.0, 0, "first pin released on abort");
        assert_eq!(b.0, 0, "second pin released on abort");
        assert!(a.2.is_none(), "first non-durable binding cleared on abort");
        assert!(b.2.is_none(), "second non-durable binding cleared on abort");
    }

    /// Dropped with NO tokio runtime to spawn cleanup (a sync teardown): the
    /// guard does NOT panic — it emits the LOUD `tracing::error` and leaves the
    /// conservative-safe `reserve_refs > 0` residue (crash-equivalent; trust
    /// repair reclaims). Locks the graceful no-runtime branch.
    #[test]
    fn reservation_guard_no_runtime_does_not_panic() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (db, gate, root, artifact) = rt.block_on(acquired_root("github.com/me/A"));
        // Build + drop OUTSIDE any runtime context: `Handle::try_current()` = Err.
        let guard = ReservationGuard::new(
            Some(gate),
            artifact,
            vec![TofuReservation::Held(root.clone())],
        );
        drop(guard); // No current runtime → tracing::error, no spawn, no panic.
        let (refs, durable, _) = rt.block_on(reserve_state(&db, &root));
        assert_eq!(
            refs, 1,
            "no-runtime drop cannot clean up; ref conservatively kept"
        );
        assert!(!durable);
    }
}
