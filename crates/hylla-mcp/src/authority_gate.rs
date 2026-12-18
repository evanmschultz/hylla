//! Authority-gate RESOLVER (G14-B2) — the ONE shared helper every bounded
//! read tool (B3/B4) calls to turn its loose call-authority args + the server's
//! [`AuthorityBinding`] into a CONCRETE, storage-resolved [`BoundedRead`].
//!
//! Why one helper: the authority model rests on the pin being
//! resolved IDENTICALLY at every tool — a per-tool re-implementation would let
//! one tool's rounding/clamp drift from another's and open a scope hole. So the
//! resolve-and-enforce sequence lives here once:
//!
//! 1. loose parts → [`AuthorityBinding::from_optional_parts`] (AC1: partial or
//!    absent call authority fails LOUD as [`McpError::AuthorityMissing`] BEFORE
//!    any storage touch);
//! 2. an explicit `snapshot:` pin or range bound landing in the GDD WORKING
//!    band is REFUSED
//!    ([`reject_working_band_pin`]): a working overlay belongs to the edit
//!    session that opened it, and this funnel carries NO session identity, so
//!    answering such a pin would hand a session-less reader another session's
//!    in-flight bytes. The GDD legs that legitimately read their own overlay
//!    never enter here — they route through the session-pinned write/read gate
//!    ([`enforce_write_authority`]), which is what tells the two apart;
//! 3. `version_pin` → a CONCRETE [`Snapshot`] (AC2): a [`VersionPin::Snapshot`]
//!    passes through; [`VersionPin::Release`]/[`VersionPin::GitHash`] resolve via
//!    the tested [`resolve_version_range`]/[`resolve_git_hash_range`] joins;
//!    [`VersionPin::Latest`] resolves to the artifact's current committed HEAD
//!    AT CALL TIME — the returned value is a snapshot-in-time, never a live
//!    ceiling (AC5);
//! 4. optional `version_range` → [`SnapshotBounds`] through the same resolvers;
//!    a resolved upper past the pin is [`McpError::SnapshotBoundExceeded`],
//!    NEVER clamped (AC3);
//! 5. when the server binding is `Some`, the call's artifact+branch must EQUAL
//!    the binding's and the resolved pin must be `<=` the binding's resolved
//!    ceiling — else artifact-out-of-scope / branch-mismatch /
//!    snapshot-bound-exceeded; `None` = unbound serve, call authority used as-is
//!    (AC4).
//!
//! Error mapping: resolution/storage failures reuse [`McpError::AuthorityMissing`]
//! — the G14-A contract defines no dedicated infra/unresolvable variant and
//! extending `error.rs` is outside this unit's scope; the failure is still TYPED
//! and fail-loud (never a silent unbounded read), and the `detail` names the
//! underlying cause.

use hylla_model::{ArtifactRef, Scope, Snapshot, SnapshotPredicate, VersionScheme};
use hylla_storage::{SnapshotVersion, Storage, StorageError};

use crate::authority::{AuthorityBinding, ShadowSessionIdentity, VersionPin, VersionRange};
use crate::error::McpError;
use crate::tools::resolve::{
    ReleaseBound, ResolveError, SnapshotBounds, resolve_git_hash_range, resolve_version_range,
};

/// A fully-resolved, CONCRETE bounded-read plan — the output every B3/B4 read
/// tool feeds into a storage query.
///
/// Every field is concrete at construction: `at` is a fixed
/// [`SnapshotPredicate::At`] (the pinned read point, resolved from the
/// `version_pin` at call time — a later ingest does NOT retroactively widen it,
/// AC5), and `window` (if any) is a resolved [`SnapshotBounds`] whose upper is
/// guaranteed `<=` the pin (AC3).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BoundedRead {
    /// The single artifact+branch this read may touch (the call's, validated
    /// EQUAL to the binding's when bound).
    pub artifact_ref: ArtifactRef,
    /// The resolved point-in-time read predicate — `As-of` the concrete pinned
    /// snapshot. `At` (not an inequality) because the pin fixes THE snapshot a
    /// bound spawn reads at (see the `version_pin` doc).
    pub at: SnapshotPredicate,
    /// The optional resolved diff window (`version_range` → snapshot bounds);
    /// `None` when the call carried no range.
    ///
    /// AUTHORITY CEILING GUARD, not a result filter: it is validated `upper <=`
    /// the pin (AC3) then carried as metadata — the R read tools (B3) do NOT
    /// consume it to narrow their rows; a later diff/range tool (B4/B5) may.
    pub window: Option<SnapshotBounds>,
    /// HEAD when the call or its ceiling already needed it. Never reused across calls.
    pub(crate) latest: Option<Snapshot>,
}

/// The graph gate sends the launch tuple on every call. It identifies the
/// connection; only the artifact's published snapshot selects the read point.
pub(crate) async fn resolve_published_graph(
    artifact_id: &str,
    branch: &str,
    pin: Option<&str>,
    range: Option<&str>,
    binding: Option<&AuthorityBinding>,
    storage: &dyn Storage,
) -> Result<BoundedRead, McpError> {
    let mismatch = || McpError::AuthorityMissing {
        detail: "published graph requires the exact concrete launch tuple".into(),
    };
    let launch = binding.ok_or_else(mismatch)?;
    let VersionPin::Snapshot(snapshot) = launch.version_pin else {
        return Err(mismatch());
    };
    if snapshot.value() <= 0
        || !snapshot.is_committed()
        || launch.version_range.is_some()
        || launch.identity.is_some()
        || range.is_some()
        || pin != Some(format!("snapshot:{}", snapshot.value()).as_str())
    {
        return Err(mismatch());
    }
    if artifact_id != launch.artifact.artifact_id.as_str() {
        return Err(McpError::ArtifactOutOfScope {
            artifact_id: artifact_id.into(),
        });
    }
    if branch != launch.artifact.branch.as_str() {
        return Err(McpError::BranchMismatch {
            requested: branch.into(),
            pinned: launch.artifact.branch.to_string(),
        });
    }
    // graph_head includes rows applied by an ingest that has not published yet.
    let published = storage
        .get_artifact(&launch.artifact)
        .await
        .map_err(map_storage_err)?
        .latest_version;
    if published.value() <= 0 || !published.is_committed() {
        return Err(McpError::AuthorityMissing {
            detail: "graph has no published committed snapshot".into(),
        });
    }
    Ok(BoundedRead {
        artifact_ref: launch.artifact.clone(),
        at: SnapshotPredicate::At(published),
        window: None,
        latest: None,
    })
}

/// Resolves loose call-authority args + the server [`AuthorityBinding`] into a
/// concrete [`BoundedRead`], enforcing the pin/branch/artifact gates (AC1–AC5).
///
/// `binding: None` = an UNBOUND (manual) serve — the call authority is used
/// as-is with no ceiling/identity gate. `binding: Some(b)` = a lagom-pinned
/// spawn — the call must stay inside `b` (artifact+branch equality, pin `<=`
/// ceiling), else a typed refusal.
///
/// # Errors
/// - [`McpError::AuthorityMissing`] — partial/absent call tuple (AC1), OR a
///   pin/range that does not resolve to a concrete snapshot (unknown
///   release/hash, storage failure).
/// - [`McpError::ArtifactOutOfScope`] / [`McpError::BranchMismatch`] — bound
///   spawn, call identity ≠ pinned identity (AC4).
/// - [`McpError::SnapshotBoundExceeded`] — a resolved range upper past the pin
///   (AC3), or the call pin past the binding's ceiling (AC4). Never clamped.
pub async fn resolve_bounded_read(
    artifact_id: Option<String>,
    branch: Option<String>,
    version_pin: Option<VersionPin>,
    version_range: Option<VersionRange>,
    binding: Option<&AuthorityBinding>,
    storage: &dyn Storage,
) -> Result<BoundedRead, McpError> {
    // AC1: partial tuple = typed AuthorityMissing (from_optional_parts); an
    // ALL-none tuple resolves to Ok(None) there, but a bounded read has nothing
    // to resolve without the full triple — so that is fail-loud too. Both BEFORE
    // any storage access.
    let call = AuthorityBinding::from_optional_parts(
        artifact_id,
        branch,
        version_pin,
        version_range,
        None,
    )?
    .ok_or_else(|| McpError::AuthorityMissing {
        detail: "bounded read requires artifact_id + branch + version_pin".into(),
    })?;

    // AC4 identity half (no storage): a bound spawn's artifact+branch is the
    // fixed identity key — a mismatch is refused before any resolution work.
    if let Some(b) = binding {
        if call.artifact.artifact_id != b.artifact.artifact_id {
            return Err(McpError::ArtifactOutOfScope {
                artifact_id: call.artifact.artifact_id.to_string(),
            });
        }
        if call.artifact.branch != b.artifact.branch {
            return Err(McpError::BranchMismatch {
                requested: call.artifact.branch.to_string(),
                pinned: b.artifact.branch.to_string(),
            });
        }
    }

    // Session isolation: the pin is the ONLY thing between a session-less read
    // and an edit session's private overlay, so refuse a working-band pin HERE,
    // before any storage touch — never by filtering rows after the read (the
    // rows are already in hand by then) and never by coercing the pin down to a
    // committed band (that answers a question the caller did not ask). A range
    // bound is held to the same rule: it is the same caller-spelled value, and a
    // tool that reads its window must not be the one place the gate is absent.
    reject_working_band_pin("version_pin", &call.version_pin)?;
    if let Some(range) = &call.version_range {
        for bound in [range.lower.as_ref(), range.upper.as_ref()]
            .into_iter()
            .flatten()
        {
            reject_working_band_pin("version_range", bound)?;
        }
    }

    // AC2: the pin → the concrete read point (and the range's own ceiling).
    let at_snap = resolve_pin(&call.version_pin, &call.artifact, storage).await?;
    let mut latest = matches!(call.version_pin, VersionPin::Latest).then_some(at_snap);

    // AC3: range → snapshot bounds; a resolved upper past the pin is fail-loud,
    // NEVER clamped down to the pin.
    let window = match &call.version_range {
        None => None,
        Some(range) => {
            let bounds = resolve_range(range, &call.artifact, storage).await?;
            if let Some(upper) = bounds.upper
                && upper > at_snap
            {
                return Err(McpError::SnapshotBoundExceeded {
                    requested: upper.value(),
                    ceiling: at_snap.value(),
                });
            }
            Some(bounds)
        }
    };

    // AC4 ceiling half: the call pin must sit at/under the binding's resolved
    // ceiling — a bound spawn can never read past its pin.
    if let Some(b) = binding {
        let ceiling = if b.version_pin == call.version_pin {
            at_snap
        } else {
            resolve_pin(&b.version_pin, &b.artifact, storage).await?
        };
        if matches!(b.version_pin, VersionPin::Latest) {
            latest = Some(ceiling);
        }
        if at_snap > ceiling {
            return Err(McpError::SnapshotBoundExceeded {
                requested: at_snap.value(),
                ceiling: ceiling.value(),
            });
        }
    }

    Ok(BoundedRead {
        artifact_ref: call.artifact,
        at: SnapshotPredicate::At(at_snap),
        window,
        latest,
    })
}

/// A session-less bounded read was pinned INSIDE the GDD working band.
///
/// Rendered into [`McpError::AuthorityMissing`]'s `detail` — the module's typed
/// fail-loud surface — as ONE single-sourced sentence, so the refusal message
/// cannot drift between the gate and a caller that reproduces it.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "{arg} `snapshot:{pin}` names working sub-sequence {seq} inside committed band {band}: \
     working overlays are session-scoped and a session-less read cannot address one — pin the \
     committed band instead"
)]
pub(crate) struct WorkingBandPinRefused {
    /// The call argument that carried the value: `version_pin` or a
    /// `version_range` bound.
    pub(crate) arg: &'static str,
    /// The refused packed snapshot value, exactly as the caller spelled it.
    pub(crate) pin: i64,
    /// The committed band the value sits inside.
    pub(crate) band: i64,
    /// The working sub-sequence packed into the value.
    pub(crate) seq: i64,
}

/// Refuses an EXPLICIT `snapshot:` pin that lands in the GDD working band.
///
/// The predicate is `value >= SCALE && !is_committed()`, NOT bare
/// [`Snapshot::is_working`]: a legacy raw sub-`SCALE` row (`Snapshot::new(7)`)
/// reports working by that same modulo while being ordinary committed content,
/// so refusing on `is_working` alone would deny readable history.
///
/// Only the [`VersionPin::Snapshot`] arm needs it, which is what keeps this a
/// pure pre-storage predicate: `Release`/`GitHash` resolve through
/// `snapshot_versions`, whose rows are committed stamps, and `Latest` already
/// collapses a working head to its committed base ([`head_committed`]).
fn reject_working_band_pin(arg: &'static str, pin: &VersionPin) -> Result<(), McpError> {
    let VersionPin::Snapshot(s) = pin else {
        return Ok(());
    };
    if s.value() < Snapshot::SCALE || s.is_committed() {
        return Ok(());
    }
    Err(McpError::AuthorityMissing {
        detail: WorkingBandPinRefused {
            arg,
            pin: s.value(),
            band: s.band(),
            seq: s.seq(),
        }
        .to_string(),
    })
}

/// Resolves ONE [`VersionPin`] to a concrete committed [`Snapshot`] (AC2).
///
/// `Snapshot` passes through; `Release`/`GitHash` resolve as a single-point
/// (`min == max`) fold through the tested range resolvers — an EXACT recorded
/// release/hash yields `lower == upper`, anything else fails loud there;
/// `Latest` reads the artifact's committed HEAD once, AT CALL TIME.
async fn resolve_pin(
    pin: &VersionPin,
    artifact: &ArtifactRef,
    storage: &dyn Storage,
) -> Result<Snapshot, McpError> {
    match pin {
        VersionPin::Snapshot(s) => Ok(*s),
        VersionPin::Release(v) => {
            let mappings = fetch_mappings(artifact, storage).await?;
            let bounds = resolve_version_range(
                &mappings,
                Some(VersionScheme::SemverDecimal),
                Some(ReleaseBound::Semver(*v)),
                Some(ReleaseBound::Semver(*v)),
            )
            .map_err(map_resolve_err)?;
            point_of(bounds)
        }
        VersionPin::GitHash(h) => {
            let mappings = fetch_mappings(artifact, storage).await?;
            let bounds =
                resolve_git_hash_range(&mappings, Some(h), Some(h)).map_err(map_resolve_err)?;
            point_of(bounds)
        }
        VersionPin::Latest => head_committed(artifact, storage).await,
    }
}

/// The artifact's current committed HEAD snapshot (`@LATEST`), read once via
/// [`Storage::latest_open_snapshot`] so the pin is a snapshot in time. A
/// working-band head collapses to its committed BASE (`committed(band)`) — the
/// pin is a committed ceiling, never a mid-session working seq.
async fn head_committed(
    artifact: &ArtifactRef,
    storage: &dyn Storage,
) -> Result<Snapshot, McpError> {
    let head = storage
        .latest_open_snapshot(&Scope::Artifact(artifact.clone()))
        .await
        .map_err(map_storage_err)?;
    let snap = Snapshot::new(head);
    if snap.is_working() {
        Snapshot::committed(snap.band()).map_err(|e| McpError::AuthorityMissing {
            detail: format!("@LATEST committed-base overflow: {e}"),
        })
    } else {
        Ok(snap)
    }
}

/// Which single [`VersionPin`] encoding a range endpoint uses — a fixed diff
/// window pins concrete bounds of ONE kind (Snapshot/Release/GitHash); the
/// resolver rejects a mixed-kind or `@LATEST` range (a live/heterogeneous
/// window is not a fixed pin).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RangeKind {
    Snapshot,
    Release,
    GitHash,
}

/// Resolves a fixed [`VersionRange`] to concrete [`SnapshotBounds`] through the
/// tested resolvers (AC3). Both endpoints must share ONE [`RangeKind`]:
/// `Snapshot` bounds map directly; `Release`/`GitHash` bounds route through
/// [`resolve_version_range`]/[`resolve_git_hash_range`]. A mixed-kind or
/// `@LATEST`-bearing range is fail-loud [`McpError::AuthorityMissing`] — a fixed
/// window cannot span incomparable encodings nor a live head.
async fn resolve_range(
    range: &VersionRange,
    artifact: &ArtifactRef,
    storage: &dyn Storage,
) -> Result<SnapshotBounds, McpError> {
    // Present bounds are >= 1 (VersionRange forbids both-None); require a single
    // shared kind across them.
    let present: Vec<&VersionPin> = [range.lower.as_ref(), range.upper.as_ref()]
        .into_iter()
        .flatten()
        .collect();
    let kinds: Vec<RangeKind> = present
        .iter()
        .map(|p| pin_kind(p))
        .collect::<Result<_, _>>()?;
    if kinds.windows(2).any(|w| w[0] != w[1]) {
        return Err(McpError::AuthorityMissing {
            detail: "version_range mixes incompatible pin kinds".into(),
        });
    }
    match kinds[0] {
        RangeKind::Snapshot => Ok(SnapshotBounds {
            lower: range.lower.as_ref().map(as_snapshot),
            upper: range.upper.as_ref().map(as_snapshot),
        }),
        RangeKind::Release => {
            let mappings = fetch_mappings(artifact, storage).await?;
            resolve_version_range(
                &mappings,
                Some(VersionScheme::SemverDecimal),
                range.lower.as_ref().map(as_release_bound),
                range.upper.as_ref().map(as_release_bound),
            )
            .map_err(map_resolve_err)
        }
        RangeKind::GitHash => {
            let mappings = fetch_mappings(artifact, storage).await?;
            resolve_git_hash_range(
                &mappings,
                range.lower.as_ref().map(as_git_hash),
                range.upper.as_ref().map(as_git_hash),
            )
            .map_err(map_resolve_err)
        }
    }
}

/// The [`RangeKind`] of a range endpoint; `@LATEST` in a fixed window is
/// fail-loud (a range pins concrete bounds, never a live head).
fn pin_kind(pin: &VersionPin) -> Result<RangeKind, McpError> {
    match pin {
        VersionPin::Snapshot(_) => Ok(RangeKind::Snapshot),
        VersionPin::Release(_) => Ok(RangeKind::Release),
        VersionPin::GitHash(_) => Ok(RangeKind::GitHash),
        VersionPin::Latest => Err(McpError::AuthorityMissing {
            detail: "version_range cannot use @LATEST (a range pins concrete bounds)".into(),
        }),
    }
}

/// Extracts the [`Snapshot`] of a kind-checked `Snapshot` endpoint. Callers
/// gate on [`RangeKind::Snapshot`] first, so any other variant is an internal
/// contract breach.
fn as_snapshot(pin: &VersionPin) -> Snapshot {
    match pin {
        VersionPin::Snapshot(s) => *s,
        _ => unreachable!("as_snapshot called on a non-Snapshot pin (kind pre-checked)"),
    }
}

/// The semver [`ReleaseBound`] of a kind-checked `Release` endpoint.
fn as_release_bound(pin: &VersionPin) -> ReleaseBound {
    match pin {
        VersionPin::Release(v) => ReleaseBound::Semver(*v),
        _ => unreachable!("as_release_bound called on a non-Release pin (kind pre-checked)"),
    }
}

/// The commit hash of a kind-checked `GitHash` endpoint.
fn as_git_hash(pin: &VersionPin) -> &str {
    match pin {
        VersionPin::GitHash(h) => h.as_str(),
        _ => unreachable!("as_git_hash called on a non-GitHash pin (kind pre-checked)"),
    }
}

/// The single point a `min == max` range fold resolves to — an exact recorded
/// release/hash yields `lower == upper`, so `lower` IS the point. `lower: None`
/// is unreachable (the caller always passes a bound) but fails loud rather than
/// silently widening.
fn point_of(bounds: SnapshotBounds) -> Result<Snapshot, McpError> {
    bounds.lower.ok_or_else(|| McpError::AuthorityMissing {
        detail: "version_pin resolved to an unbounded window".into(),
    })
}

/// Reads the artifact's `snapshot_versions` mapping rows the release/hash
/// resolvers walk.
async fn fetch_mappings(
    artifact: &ArtifactRef,
    storage: &dyn Storage,
) -> Result<Vec<SnapshotVersion>, McpError> {
    storage
        .snapshot_versions(artifact)
        .await
        .map_err(map_storage_err)
}

/// Maps a [`ResolveError`] (unknown release/hash, out-of-range, empty window)
/// onto the typed [`McpError::AuthorityMissing`] surface — the pin/range names a
/// point that does not exist, so the authority reference is unresolvable
/// (fail-loud, never a silent unbounded read).
fn map_resolve_err(e: ResolveError) -> McpError {
    McpError::AuthorityMissing {
        detail: format!("version pin/range unresolvable: {e}"),
    }
}

/// Maps a storage failure onto the typed [`McpError::AuthorityMissing`] surface
/// (no dedicated infra variant in the G14-A contract; still typed + fail-loud).
fn map_storage_err(e: StorageError) -> McpError {
    McpError::AuthorityMissing {
        detail: format!("storage error resolving authority pin: {e}"),
    }
}

/// Authority-WRITE gate (G14-C, D4a) — the ONE shared helper every GDD
/// working-band write leg ([`AuthorityClass::WgS`](crate::registry::AuthorityClass::WgS))
/// calls to enforce its per-spawn [`AuthorityBinding`] BEFORE touching the edit
/// coordinator. The write analog of [`resolve_bounded_read`]: same single-helper
/// invariant — per-leg re-implementation is the hole (one leg's identity check
/// drifting from another's opens a cross-session/cross-artifact write path), so
/// the artifact+branch equality + write-identity presence gate lives here ONCE.
///
/// PURE by construction: takes only the call's [`ArtifactRef`] and the server
/// binding, does ZERO storage/network work — a write leg resolves its snapshot
/// band separately; this fixes only WHO may write WHERE. (The snapshot-ceiling
/// half is [`resolve_bounded_read`]'s job on the read side; a WgS leg pairs the
/// two.)
///
/// Semantics:
/// - `binding == None` → unbound (manual) serve, no authority to enforce →
///   `Ok(None)` pass-through (the leg proceeds with no pinned identity);
/// - bound, `call.artifact_id != binding.artifact_id` →
///   [`McpError::ArtifactOutOfScope`] (never leak another artifact's subtree);
/// - bound, `call.branch != binding.branch` → [`McpError::BranchMismatch`]
///   (branch is part of the identity key, never a wildcard);
/// - bound with a HOLLOW-or-absent `identity` → [`McpError::WriteIdentityRequired`]:
///   a WgS write MUST land in a fixed session/shadow band, so a bound spawn whose
///   pinned identity is `None` OR a hollow `Some(all-None)` shape (pins nothing —
///   [`ShadowSessionIdentity::is_hollow`]) is refused LOUD rather than writing to
///   the live graph;
/// - bound with a NON-HOLLOW `identity == Some(id)` → `Ok(Some(id.clone()))` — the
///   fixed identity the leg threads into its working-band write (the agent cannot
///   forge another).
///
/// # Errors
/// [`McpError::ArtifactOutOfScope`] / [`McpError::BranchMismatch`] /
/// [`McpError::WriteIdentityRequired`] per the matrix above; all refusal-class
/// (`invalid_params`) so a bound client branches on the typed condition.
pub(crate) fn enforce_write_authority(
    call: &ArtifactRef,
    binding: Option<&AuthorityBinding>,
) -> Result<Option<ShadowSessionIdentity>, McpError> {
    let Some(b) = binding else {
        // Unbound serve: no pinned authority → nothing to enforce, no identity.
        return Ok(None);
    };
    if call.artifact_id != b.artifact.artifact_id {
        return Err(McpError::ArtifactOutOfScope {
            artifact_id: call.artifact_id.to_string(),
        });
    }
    if call.branch != b.artifact.branch {
        return Err(McpError::BranchMismatch {
            requested: call.branch.to_string(),
            pinned: b.artifact.branch.to_string(),
        });
    }
    // A bound WgS write with no pinned identity — OR a HOLLOW `Some(all-None)`
    // one that pins nothing (D4a MAJOR fix) — has nowhere legitimate to land:
    // refuse rather than fall back to a live-graph write. `is_hollow` is the
    // single-sourced non-hollow predicate (authority.rs), so the presence gate
    // and the identity type never disagree on what "pinned" means.
    match &b.identity {
        Some(id) if !id.is_hollow() => Ok(Some(id.clone())),
        _ => Err(McpError::WriteIdentityRequired),
    }
}

/// Authority write-BAND ceiling gate (lagom bounds gate WRITES
/// too, not just reads) — the ONE shared helper every `Wm` write handler that
/// mints at a band NOT fixed by the read pin routes, so the whole class is closed
/// at a single funnel and a per-tool omission can never reopen it.
///
/// The hole it closes: `hylla_submit_concepts` mints its `expresses` edges at a
/// CALLER-CHOSEN `edge_version` band, independent of the authority `version_pin`.
/// A spawn bound at `Snapshot(N)` could pass `edge_version = M > N` and stamp
/// COMMITTED graph state PAST the ceiling the read side is held to — minting
/// authority beyond the pin. (`hylla_submit_summary` stamps at the target node's
/// OWN committed band; `resolve_authority`'s `@LATEST` ceiling already bounds HEAD
/// — hence every committed band — `<=` the pin, so this gate is the belt to that
/// funnel's suspenders there: it keeps the Wm write-band class uniformly closed so
/// a future per-item version arg cannot silently reopen it.)
///
/// `ceiling` is the resolving read's [`BoundedRead::at`] — always a point-in-time
/// [`SnapshotPredicate::At`] by `resolve_bounded_read`'s construction; any other
/// comparator is an internal contract breach, refused LOUD (never a silent pass).
///
/// # Errors
/// - `binding == None` (unbound orch serve) → `Ok(())`: an unbound call chooses
///   its own band, unchanged.
/// - bound, `write_band > ceiling` → [`McpError::SnapshotBoundExceeded`] naming
///   BOTH the requested band and the ceiling (never clamped).
/// - bound, non-`At` ceiling → [`McpError::AuthorityMissing`] (contract breach).
pub(crate) fn enforce_write_band_ceiling(
    write_band: Snapshot,
    ceiling: SnapshotPredicate,
    binding: Option<&AuthorityBinding>,
) -> Result<(), McpError> {
    if binding.is_none() {
        return Ok(());
    }
    let SnapshotPredicate::At(ceiling) = ceiling else {
        return Err(McpError::AuthorityMissing {
            detail: "bounded-read ceiling is not a point-in-time `At` predicate".into(),
        });
    };
    if write_band > ceiling {
        return Err(McpError::SnapshotBoundExceeded {
            requested: write_band.value(),
            ceiling: ceiling.value(),
        });
    }
    Ok(())
}

/// EM4B orch-only settings-admin refusal: a lagom-BOUND spawn — a gated
/// agent — reached an [`AuthorityClass::Sm`](crate::registry::AuthorityClass::Sm)
/// settings tool. The model-tiering settings family (`hylla_settings_model_*`) is
/// orch-only + config-mutation-free: a bound spawn can never read OR
/// mint it, so it is refused LOUD before any settings.db touch. Carries the wire
/// name for the caller to branch on.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
#[error(
    "settings-admin-forbidden: tool `{wire_name}` is orch-only; a lagom-bound (gated) spawn cannot read or mutate model settings"
)]
pub(crate) struct SettingsAdminForbidden {
    /// The `hylla_settings_model_*` wire name that was refused.
    pub wire_name: String,
}

/// Orch-only gate for the [`AuthorityClass::Sm`](crate::registry::AuthorityClass::Sm)
/// settings-admin family (EM4B) — the authority analog of
/// [`enforce_write_authority`] for a class whose rule is the INVERSE: a WgS write
/// REQUIRES a bound session identity, an Sm settings op FORBIDS a bound spawn.
///
/// `binding == None` = a serve with no authority tuple → `Ok(())`. Every serve
/// started by hand runs so, whoever started it, and so does a minted board
/// connection, whose limit alone narrows its tools. `binding == Some(_)` = ANY
/// lagom-pinned spawn (a gated internal/workflow agent) → refused
/// [`SettingsAdminForbidden`].
///
/// Structural and explicitly NON-WIDENABLE by policy: there is no Sm pin
/// dimension a lagom policy could grant. The shared MCP dispatcher applies this
/// predicate to every registry-classified Sm call, so the class is orch-only BY
/// CONSTRUCTION and a gated agent cannot self-grant settings-admin authority no
/// matter how its policy is minted.
///
/// # Errors
/// [`SettingsAdminForbidden`] naming `wire_name` when a bound spawn calls the tool.
pub(crate) fn enforce_orch_only(
    wire_name: &str,
    binding: Option<&AuthorityBinding>,
) -> Result<(), SettingsAdminForbidden> {
    match binding {
        None => Ok(()),
        Some(_) => Err(SettingsAdminForbidden {
            wire_name: wire_name.to_owned(),
        }),
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::{Scope, Version};
    use hylla_storage::SnapshotVersion;
    use hylla_storage_sqlite::SqliteStorage;
    use hylla_test_support::fixtures::{make_changeset, make_node};
    use pretty_assertions::assert_eq;

    use super::*;
    use crate::authority::VersionRange;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("github.com/me/foo", "main").unwrap()
    }

    /// An in-memory SQLite store with `count` committed snapshot bands seeded as
    /// open node windows (so `graph_head.max_snapshot` = the top committed
    /// band), plus one `snapshot_versions` mapping per band: band `n` carries
    /// release `v{n}.0.0` and git hash `h{n}`.
    async fn seeded(count: i64) -> SqliteStorage {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");
        let art = artifact();
        for n in 1..=count {
            let snap = Snapshot::committed(n).unwrap();
            let node = make_node(&art, &format!("fn_{n}"), snap.value());
            storage
                .apply(make_changeset(Scope::Artifact(art.clone()), vec![node]))
                .await
                .expect("apply");
            storage
                .record_snapshot_version(
                    &art,
                    &SnapshotVersion {
                        snapshot: snap,
                        version: Some(hylla_model::ReleaseStamp::semver(
                            Version::from_semver(n as u32, 0, 0).unwrap(),
                        )),
                        label: None,
                        git_hash: Some(format!("h{n}")),
                    },
                )
                .await
                .expect("record mapping");
        }
        storage
    }

    async fn resolve(
        pin: VersionPin,
        range: Option<VersionRange>,
        binding: Option<&AuthorityBinding>,
        storage: &SqliteStorage,
    ) -> Result<BoundedRead, McpError> {
        resolve_bounded_read(
            Some("github.com/me/foo".into()),
            Some("main".into()),
            Some(pin),
            range,
            binding,
            storage,
        )
        .await
    }

    fn bound_to(pin: VersionPin) -> AuthorityBinding {
        AuthorityBinding {
            artifact: artifact(),
            version_pin: pin,
            version_range: None,
            identity: None,
        }
    }

    #[tokio::test]
    async fn graph_reader_follows_publication_but_not_pending_rows_or_caller_pins() {
        use crate::tools::search::ToolError;
        use crate::{HyllaServer, ScopeBinding};
        use std::sync::Arc;

        async fn read(server: &HyllaServer) -> Result<BoundedRead, ToolError> {
            server
                .resolve_authority(
                    artifact().artifact_id.to_string(),
                    "main".into(),
                    Some("snapshot:1000000"),
                    None,
                )
                .await
        }

        let db = Arc::new(seeded(1).await);
        let launch = Snapshot::committed(1).unwrap();
        let binding = bound_to(VersionPin::Snapshot(launch));
        let scope = ScopeBinding::unrestricted().with_authority(Some(binding));
        let fixed = HyllaServer::new(scope.clone(), db.clone());
        let graph = HyllaServer::new(scope.for_published_graph().unwrap(), db.clone());
        let art = artifact();
        let id = art.artifact_id.as_str();
        let mut meta = hylla_storage::ArtifactMeta {
            display_name: "fixture".into(),
            latest_version: launch,
            split_label: None,
            structural_only: false,
        };
        db.upsert_artifact(&artifact(), &meta).await.unwrap();
        let candidate = Snapshot::committed(2).unwrap();
        crate::testing::apply_pending_candidate(
            &db,
            &art,
            vec![make_node(&art, "fn_2", candidate.value())],
            vec![],
        )
        .await;
        let first = read(&graph).await.unwrap();
        assert_eq!(first.at, at(1));
        assert!(matches!(
            graph.reads_head(id.into(), "main".into(), &first).await,
            Err(ToolError::PendingIngest)
        ));
        assert!(matches!(
            graph.ensure_same_publication(&first).await,
            Err(ToolError::PendingIngest)
        ));

        db.abandon_ingest_candidate(&art, candidate).await.unwrap();
        meta.latest_version = candidate;
        db.upsert_artifact(&artifact(), &meta).await.unwrap();
        assert_eq!(read(&graph).await.unwrap().at, at(2));
        assert_eq!(read(&fixed).await.unwrap().at, at(1));
        fixed.ensure_same_publication(&first).await.unwrap();
        assert!(matches!(
            graph.ensure_same_publication(&first).await,
            Err(ToolError::StalePublication)
        ));
        for (name, branch, pin, range) in [
            ("other", "main", Some("snapshot:1000000"), None),
            (id, "dev", Some("snapshot:1000000"), None),
            (id, "main", Some("@LATEST"), None),
            (id, "main", Some("snapshot:2000000"), None),
            (id, "main", None, None),
            (
                id,
                "main",
                Some("snapshot:1000000"),
                Some("snapshot:1000000.."),
            ),
        ] {
            assert!(
                graph
                    .resolve_authority(name.into(), branch.into(), pin, range)
                    .await
                    .is_err(),
                "{name} {branch} {pin:?} {range:?}"
            );
        }
        for invalid in [Snapshot::new(0), Snapshot::working(2, 1).unwrap()] {
            meta.latest_version = invalid;
            db.upsert_artifact(&artifact(), &meta).await.unwrap();
            assert!(read(&graph).await.is_err(), "{invalid:?}");
        }
    }

    #[tokio::test]
    async fn ac1_partial_call_authority_is_authority_missing_before_storage() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        // branch + version_pin absent → partial tuple, fails loud pre-storage
        // (no schema even ensured).
        let err = resolve_bounded_read(
            Some("github.com/me/foo".into()),
            None,
            None,
            None,
            None,
            &storage,
        )
        .await
        .unwrap_err();
        assert!(matches!(err, McpError::AuthorityMissing { .. }));
    }

    #[tokio::test]
    async fn ac1_absent_call_authority_is_authority_missing() {
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        let err = resolve_bounded_read(None, None, None, None, None, &storage)
            .await
            .unwrap_err();
        match err {
            McpError::AuthorityMissing { detail } => {
                assert!(
                    detail.contains("requires"),
                    "names the required tuple: {detail}"
                );
            }
            other => panic!("expected AuthorityMissing, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn ac2_snapshot_pin_passes_through_concrete() {
        let storage = seeded(2).await;
        let got = resolve(
            VersionPin::Snapshot(Snapshot::committed(1).unwrap()),
            None,
            None,
            &storage,
        )
        .await
        .unwrap();
        assert_eq!(
            got.at,
            SnapshotPredicate::At(Snapshot::committed(1).unwrap())
        );
        assert_eq!(got.window, None);
    }

    #[tokio::test]
    async fn ac2_release_pin_resolves_via_mapping() {
        let storage = seeded(3).await;
        let got = resolve(
            VersionPin::Release(Version::from_semver(2, 0, 0).unwrap()),
            None,
            None,
            &storage,
        )
        .await
        .unwrap();
        // v2.0.0 recorded at committed band 2.
        assert_eq!(
            got.at,
            SnapshotPredicate::At(Snapshot::committed(2).unwrap())
        );
    }

    #[tokio::test]
    async fn ac2_git_hash_pin_resolves_via_mapping() {
        let storage = seeded(3).await;
        let got = resolve(VersionPin::GitHash("h3".into()), None, None, &storage)
            .await
            .unwrap();
        assert_eq!(
            got.at,
            SnapshotPredicate::At(Snapshot::committed(3).unwrap())
        );
    }

    #[tokio::test]
    async fn ac2_unknown_release_pin_is_typed_authority_missing() {
        let storage = seeded(2).await;
        let err = resolve(
            VersionPin::Release(Version::from_semver(9, 0, 0).unwrap()),
            None,
            None,
            &storage,
        )
        .await
        .unwrap_err();
        assert!(matches!(err, McpError::AuthorityMissing { .. }));
    }

    #[tokio::test]
    async fn ac2_latest_resolves_to_current_committed_head() {
        let storage = seeded(2).await;
        let got = resolve(VersionPin::Latest, None, None, &storage)
            .await
            .unwrap();
        assert_eq!(
            got.at,
            SnapshotPredicate::At(Snapshot::committed(2).unwrap())
        );
    }

    #[tokio::test]
    async fn ac5_latest_is_snapshot_in_time_not_a_live_ceiling() {
        let storage = seeded(2).await;
        let before = resolve(VersionPin::Latest, None, None, &storage)
            .await
            .unwrap();
        assert_eq!(
            before.at,
            SnapshotPredicate::At(Snapshot::committed(2).unwrap())
        );
        // A LATER ingest raises the head to band 3.
        let art = artifact();
        let snap3 = Snapshot::committed(3).unwrap();
        storage
            .apply(make_changeset(
                Scope::Artifact(art.clone()),
                vec![make_node(&art, "fn_new", snap3.value())],
            ))
            .await
            .expect("apply band 3");
        // The already-resolved BoundedRead is UNCHANGED (concrete value).
        assert_eq!(
            before.at,
            SnapshotPredicate::At(Snapshot::committed(2).unwrap())
        );
        // A FRESH resolve now sees band 3 — proving the earlier one was pinned.
        let after = resolve(VersionPin::Latest, None, None, &storage)
            .await
            .unwrap();
        assert_eq!(after.at, SnapshotPredicate::At(snap3));
    }

    #[tokio::test]
    async fn ac3_range_resolves_to_snapshot_bounds() {
        let storage = seeded(3).await;
        let range = VersionRange::new(
            Some(VersionPin::Release(Version::from_semver(1, 0, 0).unwrap())),
            Some(VersionPin::Release(Version::from_semver(2, 0, 0).unwrap())),
        )
        .unwrap();
        // Pin at v3.0.0 (band 3) so the range upper (band 2) is UNDER the pin.
        let got = resolve(
            VersionPin::Release(Version::from_semver(3, 0, 0).unwrap()),
            Some(range),
            None,
            &storage,
        )
        .await
        .unwrap();
        assert_eq!(
            got.window,
            Some(SnapshotBounds {
                lower: Some(Snapshot::committed(1).unwrap()),
                upper: Some(Snapshot::committed(2).unwrap()),
            })
        );
    }

    #[tokio::test]
    async fn ac3_range_upper_past_pin_is_snapshot_bound_exceeded_never_clamped() {
        let storage = seeded(3).await;
        // Range upper = v3.0.0 (band 3) but pin = v1.0.0 (band 1): upper > pin.
        let range = VersionRange::new(
            Some(VersionPin::Release(Version::from_semver(1, 0, 0).unwrap())),
            Some(VersionPin::Release(Version::from_semver(3, 0, 0).unwrap())),
        )
        .unwrap();
        let err = resolve(
            VersionPin::Release(Version::from_semver(1, 0, 0).unwrap()),
            Some(range),
            None,
            &storage,
        )
        .await
        .unwrap_err();
        assert_eq!(
            err,
            McpError::SnapshotBoundExceeded {
                requested: Snapshot::committed(3).unwrap().value(),
                ceiling: Snapshot::committed(1).unwrap().value(),
            }
        );
    }

    #[tokio::test]
    async fn ac3_git_hash_range_resolves_through_resolver() {
        let storage = seeded(3).await;
        let range = VersionRange::new(
            Some(VersionPin::GitHash("h1".into())),
            Some(VersionPin::GitHash("h2".into())),
        )
        .unwrap();
        let got = resolve(
            VersionPin::GitHash("h3".into()),
            Some(range),
            None,
            &storage,
        )
        .await
        .unwrap();
        assert_eq!(
            got.window,
            Some(SnapshotBounds {
                lower: Some(Snapshot::committed(1).unwrap()),
                upper: Some(Snapshot::committed(2).unwrap()),
            })
        );
    }

    #[tokio::test]
    async fn range_mixing_kinds_is_typed_authority_missing() {
        let storage = seeded(3).await;
        let range = VersionRange::new(
            Some(VersionPin::Snapshot(Snapshot::committed(1).unwrap())),
            Some(VersionPin::GitHash("h2".into())),
        )
        .unwrap();
        let err = resolve(VersionPin::Latest, Some(range), None, &storage)
            .await
            .unwrap_err();
        match err {
            McpError::AuthorityMissing { detail } => {
                assert!(detail.contains("incompatible"), "names the mix: {detail}")
            }
            other => panic!("expected AuthorityMissing, got {other:?}"),
        }
    }

    // --- AC4 bound-vs-call matrix ------------------------------------------

    #[tokio::test]
    async fn ac4_other_artifact_is_artifact_out_of_scope() {
        let storage = seeded(2).await;
        let binding = AuthorityBinding {
            artifact: ArtifactRef::new("github.com/me/OTHER", "main").unwrap(),
            version_pin: VersionPin::Latest,
            version_range: None,
            identity: None,
        };
        let err = resolve(VersionPin::Latest, None, Some(&binding), &storage)
            .await
            .unwrap_err();
        assert_eq!(
            err,
            McpError::ArtifactOutOfScope {
                artifact_id: "github.com/me/foo".into(),
            }
        );
    }

    #[tokio::test]
    async fn ac4_other_branch_is_branch_mismatch() {
        let storage = seeded(2).await;
        let binding = AuthorityBinding {
            artifact: ArtifactRef::new("github.com/me/foo", "dev").unwrap(),
            version_pin: VersionPin::Latest,
            version_range: None,
            identity: None,
        };
        let err = resolve(VersionPin::Latest, None, Some(&binding), &storage)
            .await
            .unwrap_err();
        assert_eq!(
            err,
            McpError::BranchMismatch {
                requested: "main".into(),
                pinned: "dev".into(),
            }
        );
    }

    #[tokio::test]
    async fn ac4_equal_identity_pin_under_ceiling_is_ok() {
        let storage = seeded(3).await;
        // Binding ceiling = band 3; call pin = band 1 (under).
        let binding = bound_to(VersionPin::Snapshot(Snapshot::committed(3).unwrap()));
        let got = resolve(
            VersionPin::Snapshot(Snapshot::committed(1).unwrap()),
            None,
            Some(&binding),
            &storage,
        )
        .await
        .unwrap();
        assert_eq!(
            got.at,
            SnapshotPredicate::At(Snapshot::committed(1).unwrap())
        );
    }

    #[tokio::test]
    async fn ac4_pin_at_ceiling_is_ok() {
        let storage = seeded(3).await;
        let binding = bound_to(VersionPin::Snapshot(Snapshot::committed(2).unwrap()));
        let got = resolve(
            VersionPin::Snapshot(Snapshot::committed(2).unwrap()),
            None,
            Some(&binding),
            &storage,
        )
        .await
        .unwrap();
        assert_eq!(
            got.at,
            SnapshotPredicate::At(Snapshot::committed(2).unwrap())
        );
    }

    #[tokio::test]
    async fn ac4_pin_over_ceiling_is_snapshot_bound_exceeded() {
        let storage = seeded(3).await;
        // Ceiling band 1; call pin band 3 (over).
        let binding = bound_to(VersionPin::Snapshot(Snapshot::committed(1).unwrap()));
        let err = resolve(
            VersionPin::Snapshot(Snapshot::committed(3).unwrap()),
            None,
            Some(&binding),
            &storage,
        )
        .await
        .unwrap_err();
        assert_eq!(
            err,
            McpError::SnapshotBoundExceeded {
                requested: Snapshot::committed(3).unwrap().value(),
                ceiling: Snapshot::committed(1).unwrap().value(),
            }
        );
    }

    #[tokio::test]
    async fn ac4_unbound_serve_uses_call_authority_as_is() {
        let storage = seeded(3).await;
        // No binding: a band-3 pin resolves with no ceiling gate.
        let got = resolve(
            VersionPin::Snapshot(Snapshot::committed(3).unwrap()),
            None,
            None,
            &storage,
        )
        .await
        .unwrap();
        assert_eq!(
            got.at,
            SnapshotPredicate::At(Snapshot::committed(3).unwrap())
        );
    }

    #[tokio::test]
    async fn ac4_latest_ceiling_resolved_at_call_time() {
        let storage = seeded(2).await;
        // Binding pinned to @LATEST (band 2); a band-2 call pin is AT the ceiling.
        let binding = bound_to(VersionPin::Latest);
        let ok = resolve(
            VersionPin::Snapshot(Snapshot::committed(2).unwrap()),
            None,
            Some(&binding),
            &storage,
        )
        .await
        .unwrap();
        assert_eq!(
            ok.at,
            SnapshotPredicate::At(Snapshot::committed(2).unwrap())
        );
        // A band-3 snapshot pin would exceed the @LATEST(=2) ceiling — but the
        // artifact has no band 3 yet; the ceiling gate still fires on the
        // resolved integers.
        let err = resolve(
            VersionPin::Snapshot(Snapshot::committed(3).unwrap()),
            None,
            Some(&binding),
            &storage,
        )
        .await
        .unwrap_err();
        assert!(matches!(err, McpError::SnapshotBoundExceeded { .. }));
    }

    // --- D4a authority-WRITE gate (`enforce_write_authority`): PURE, no storage.

    fn identity(session: &str) -> ShadowSessionIdentity {
        ShadowSessionIdentity {
            session_id: Some(session.to_owned()),
            shadow_id: None,
        }
    }

    fn bound_write(identity: Option<ShadowSessionIdentity>) -> AuthorityBinding {
        AuthorityBinding {
            artifact: artifact(),
            version_pin: VersionPin::Latest,
            version_range: None,
            identity,
        }
    }

    /// Unbound serve → no authority to enforce, no pinned identity.
    #[test]
    fn write_gate_unbound_passes_through_none() {
        assert_eq!(enforce_write_authority(&artifact(), None), Ok(None));
    }

    /// Bound + matching artifact/branch + pinned identity → the fixed identity is
    /// returned (cloned) for the leg to thread into its working-band write.
    #[test]
    fn write_gate_bound_with_identity_returns_it() {
        let binding = bound_write(Some(identity("sess-1")));
        assert_eq!(
            enforce_write_authority(&artifact(), Some(&binding)),
            Ok(Some(identity("sess-1")))
        );
    }

    /// Bound but NO pinned identity → refused loud (never a live-graph fallback).
    #[test]
    fn write_gate_bound_without_identity_is_write_identity_required() {
        let binding = bound_write(None);
        assert_eq!(
            enforce_write_authority(&artifact(), Some(&binding)),
            Err(McpError::WriteIdentityRequired)
        );
    }

    /// D4a MAJOR fix: a bound `Some(ShadowSessionIdentity)` whose fields are ALL
    /// `None` is HOLLOW — it pins nothing, so it MUST NOT satisfy the presence
    /// gate. Refused identically to an absent identity (the pre-fix gate accepted
    /// it, writing to the live graph with no forge-proof band).
    #[test]
    fn write_gate_bound_with_hollow_identity_is_write_identity_required() {
        let hollow = ShadowSessionIdentity {
            session_id: None,
            shadow_id: None,
        };
        assert!(hollow.is_hollow(), "all-None identity is hollow");
        let binding = bound_write(Some(hollow));
        assert_eq!(
            enforce_write_authority(&artifact(), Some(&binding)),
            Err(McpError::WriteIdentityRequired)
        );
    }

    /// A blank/whitespace-only id is HOLLOW (finding 10): `Some("")` / `Some("  ")`
    /// pins no discriminable band — two such spawns would compare EQUAL and share a
    /// band — so it must FAIL the presence gate identically to an absent id.
    #[test]
    fn write_gate_bound_with_blank_identity_is_write_identity_required() {
        let blank = ShadowSessionIdentity {
            session_id: Some("   ".into()),
            shadow_id: Some(String::new()),
        };
        assert!(blank.is_hollow(), "blank/whitespace ids are hollow");
        let binding = bound_write(Some(blank));
        assert_eq!(
            enforce_write_authority(&artifact(), Some(&binding)),
            Err(McpError::WriteIdentityRequired)
        );
    }

    /// A `shadow_id`-only identity is NON-hollow:
    /// the gate accepts it and returns it, proving `is_hollow` keys on EITHER id,
    /// not `session_id` alone.
    #[test]
    fn write_gate_shadow_id_only_identity_is_accepted() {
        let id = ShadowSessionIdentity {
            session_id: None,
            shadow_id: Some("shadow-1".into()),
        };
        assert!(!id.is_hollow());
        let binding = bound_write(Some(id.clone()));
        assert_eq!(
            enforce_write_authority(&artifact(), Some(&binding)),
            Ok(Some(id))
        );
    }

    /// Bound, call artifact ≠ pinned → artifact-out-of-scope, checked BEFORE the
    /// identity gate (identity presence irrelevant to a wrong-artifact call).
    #[test]
    fn write_gate_artifact_mismatch_is_out_of_scope() {
        let binding = bound_write(Some(identity("sess-1")));
        let other = ArtifactRef::new("github.com/me/other", "main").unwrap();
        assert_eq!(
            enforce_write_authority(&other, Some(&binding)),
            Err(McpError::ArtifactOutOfScope {
                artifact_id: "github.com/me/other".into(),
            })
        );
    }

    /// Bound, same artifact but different branch → branch-mismatch (branch is part
    /// of the identity key, never a wildcard).
    #[test]
    fn write_gate_branch_mismatch_is_reported() {
        let binding = bound_write(Some(identity("sess-1")));
        let other_branch = ArtifactRef::new("github.com/me/foo", "dev").unwrap();
        assert_eq!(
            enforce_write_authority(&other_branch, Some(&binding)),
            Err(McpError::BranchMismatch {
                requested: "dev".into(),
                pinned: "main".into(),
            })
        );
    }

    /// The write gate's refusals all carry their stable wire tag and classify as
    /// caller-fault `invalid_params` (bound clients branch on the typed tag).
    #[test]
    fn write_gate_refusals_carry_wire_tags_and_are_refusal_classified() {
        for (err, tag) in [
            (McpError::WriteIdentityRequired, "write-identity-required"),
            (
                McpError::ArtifactOutOfScope {
                    artifact_id: "a".into(),
                },
                "artifact-out-of-scope",
            ),
            (
                McpError::BranchMismatch {
                    requested: "dev".into(),
                    pinned: "main".into(),
                },
                "branch-mismatch",
            ),
        ] {
            let data: rmcp::ErrorData = err.into();
            assert_eq!(data.code, rmcp::model::ErrorCode::INVALID_PARAMS);
            assert_eq!(data.data.expect("carries tag")["hylla_error"], tag);
        }
    }

    // --- The write-BAND ceiling gate (`enforce_write_band_ceiling`): PURE.

    fn at(band: i64) -> SnapshotPredicate {
        SnapshotPredicate::At(Snapshot::committed(band).unwrap())
    }

    /// Unbound serve → any write band passes (the call chooses its own band).
    #[test]
    fn write_band_unbound_passes_any_band() {
        assert_eq!(
            enforce_write_band_ceiling(Snapshot::committed(9).unwrap(), at(1), None),
            Ok(())
        );
    }

    /// Bound, write band AT the ceiling → passes (`<=`, never `<`).
    #[test]
    fn write_band_bound_at_ceiling_passes() {
        let binding = bound_write(Some(identity("sess-1")));
        assert_eq!(
            enforce_write_band_ceiling(Snapshot::committed(2).unwrap(), at(2), Some(&binding)),
            Ok(())
        );
    }

    /// Bound, write band UNDER the ceiling → passes.
    #[test]
    fn write_band_bound_under_ceiling_passes() {
        let binding = bound_write(Some(identity("sess-1")));
        assert_eq!(
            enforce_write_band_ceiling(Snapshot::committed(1).unwrap(), at(3), Some(&binding)),
            Ok(())
        );
    }

    /// Bound, write band PAST the ceiling → typed refusal naming BOTH numbers,
    /// never clamped: a bound spawn cannot mint state above its pin.
    #[test]
    fn write_band_bound_over_ceiling_is_snapshot_bound_exceeded() {
        let binding = bound_write(Some(identity("sess-1")));
        assert_eq!(
            enforce_write_band_ceiling(Snapshot::committed(2).unwrap(), at(1), Some(&binding)),
            Err(McpError::SnapshotBoundExceeded {
                requested: Snapshot::committed(2).unwrap().value(),
                ceiling: Snapshot::committed(1).unwrap().value(),
            })
        );
    }

    /// A non-`At` ceiling is a contract breach (`resolve_bounded_read` only ever
    /// yields `At`) → fail LOUD, never a silent pass that would skip the gate.
    #[test]
    fn write_band_bound_non_at_ceiling_is_authority_missing() {
        let binding = bound_write(Some(identity("sess-1")));
        let bad = SnapshotPredicate::AtOrBefore(Snapshot::committed(1).unwrap());
        assert!(matches!(
            enforce_write_band_ceiling(Snapshot::committed(1).unwrap(), bad, Some(&binding)),
            Err(McpError::AuthorityMissing { .. })
        ));
    }

    // --- EM4B orch-only settings-admin gate (`enforce_orch_only`): PURE.

    /// Unbound serve (orch's own connection) → the Sm settings family passes.
    #[test]
    fn orch_only_unbound_serve_passes() {
        assert_eq!(enforce_orch_only("hylla_settings_model_set", None), Ok(()));
    }

    /// A lagom-BOUND (gated-agent) spawn → refused, naming the wire it hit —
    /// the INVERSE of the WgS write gate (bound is the DENY case here).
    #[test]
    fn orch_only_bound_spawn_is_settings_admin_forbidden() {
        let binding = bound_write(Some(identity("sess-1")));
        assert_eq!(
            enforce_orch_only("hylla_settings_model_list", Some(&binding)),
            Err(SettingsAdminForbidden {
                wire_name: "hylla_settings_model_list".into(),
            })
        );
    }

    /// Even a HOLLOW-identity binding is still a BOUND spawn → refused: the Sm
    /// gate keys on boundedness (any pinned authority), NOT on identity presence
    /// (unlike the WgS write gate, which the hollow-identity case fools into
    /// WriteIdentityRequired). A gated agent is denied regardless.
    #[test]
    fn orch_only_bound_with_hollow_identity_still_forbidden() {
        let binding = bound_write(Some(ShadowSessionIdentity {
            session_id: None,
            shadow_id: None,
        }));
        assert!(matches!(
            enforce_orch_only("hylla_settings_model_get", Some(&binding)),
            Err(SettingsAdminForbidden { .. })
        ));
    }
}

/// Session isolation over the real R tool entry: a session-less read pinned into
/// the GDD working band never surfaces another session's in-flight row.
///
/// Driven through [`crate::HyllaServer::run_node_full`] — the actual
/// `hylla_node_full` body — rather than [`read_node_at`](crate::tools::search::read_node_at),
/// because storage still answers a working `At` faithfully (that is storage's
/// job); the property under test is that the AUTHORITY funnel never asks it to.
#[cfg(test)]
mod working_band_isolation {
    use std::sync::Arc;

    use hylla_model::{Scope, SnapshotPredicate};
    use hylla_storage::{Storage, WorkingOpen, WorkingSetOp};
    use hylla_storage_sqlite::SqliteStorage;
    use hylla_test_support::fixtures::{make_changeset, make_located_node};

    use super::*;
    use crate::tools::read::NodeFullParams;
    use crate::tools::search::read_node_at;
    use crate::{HyllaServer, ScopeBinding};

    /// The overlay row's content — the exact bytes a leak surfaces, so the
    /// refutation is observable rather than inferred.
    const OVERLAY_SEGMENT: &str = "in_flight_keystrokes.rs";
    const COMMITTED_SEGMENT: &str = "already_committed.rs";
    const REGION_HEX: &str = "1122334455667788";

    fn art() -> ArtifactRef {
        ArtifactRef::new("github.com/me/isolation", "main").unwrap()
    }

    /// Committed band 1 plus ANOTHER session's open overlay at `working(1,1)`,
    /// minted through the production `advance_working_set` leg — a raw
    /// sub-`SCALE` mint would exercise the LEGACY band-0 class instead, which is
    /// exactly the class the gate must keep readable.
    async fn overlay_corpus() -> (SqliteStorage, hylla_model::Node, hylla_model::Node) {
        let a = art();
        let scope = Scope::Artifact(a.clone());
        let storage = SqliteStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("schema");

        let committed = make_located_node(
            &a,
            COMMITTED_SEGMENT,
            Snapshot::committed(1).unwrap().value(),
            REGION_HEX,
        );
        storage
            .apply(make_changeset(scope, vec![committed.clone()]))
            .await
            .expect("apply committed band 1");

        let overlay = make_located_node(
            &a,
            OVERLAY_SEGMENT,
            Snapshot::working(1, 1).unwrap().value(),
            REGION_HEX,
        );
        storage
            .advance_working_set(vec![WorkingSetOp::Open(WorkingOpen {
                node: overlay.clone(),
            })])
            .await
            .expect("another session opens its overlay");

        (storage, committed, overlay)
    }

    fn params(node: &hylla_model::Node, pin: &str) -> NodeFullParams {
        NodeFullParams {
            cursor: None,
            id: node.core.id.to_string(),
            artifact_id: art().artifact_id.to_string(),
            branch: art().branch.to_string(),
            version_pin: Some(pin.into()),
            version_range: None,
        }
    }

    /// ORACLE. Arm 1: `hylla_node_full` pinned at `SCALE*1 + 1` is REFUSED, the
    /// error names the pin, and neither the overlay's name nor its content
    /// reaches the wire. Arm 2 (control): the same tool at the committed pin
    /// still answers with the committed row. Arm 3 (control): the overlay row
    /// itself is untouched — storage still yields it at that same working `At`,
    /// so the refusal is a property of the session-less ENTRY POINT, not a
    /// blanket ban on reading working rows (which would break the GDD legs that
    /// carry a session).
    #[tokio::test]
    async fn session_less_read_refuses_a_working_band_pin_and_leaks_no_overlay() {
        let (storage, committed, overlay) = overlay_corpus().await;
        let working = Snapshot::working(1, 1).unwrap();
        let scope = Scope::Artifact(art());
        let storage: Arc<dyn Storage> = Arc::new(storage);
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::clone(&storage));

        // Arm 1 — the refusal.
        let err = server
            .run_node_full(params(&overlay, &format!("snapshot:{}", working.value())))
            .await
            .expect_err("a session-less read must not address another session's overlay");
        let rendered = format!("{err:?} {err}");
        assert!(
            rendered.contains(
                &WorkingBandPinRefused {
                    arg: "version_pin",
                    pin: working.value(),
                    band: 1,
                    seq: 1,
                }
                .to_string()
            ),
            "refusal carries the single-sourced working-band sentence naming the pin: {rendered}"
        );
        assert!(
            !rendered.contains(OVERLAY_SEGMENT),
            "REFUTED: the overlay's name/content reached the R tool's wire: {rendered}"
        );

        // Arm 2 — control: the committed pin still answers.
        let out = server
            .run_node_full(params(
                &committed,
                &format!("snapshot:{}", Snapshot::committed(1).unwrap().value()),
            ))
            .await
            .expect("a committed pin is unaffected");
        assert_eq!(out.name, COMMITTED_SEGMENT);

        // Arm 3 — control: storage still serves the overlay at the working `At`,
        // so nothing about the working band itself changed.
        let still_there = read_node_at(
            storage.as_ref(),
            &scope,
            &overlay.core.id,
            SnapshotPredicate::At(working),
        )
        .await
        .expect("the overlay row is still readable at its own working pin");
        assert_eq!(still_there.core.name.as_str(), OVERLAY_SEGMENT);
    }

    /// A pin that passes the gate because it IS committed, set above the
    /// session's band (`committed(2)` over an overlay at `working(1,1)`), must
    /// still not reach the overlay: the overlay's window `[SCALE+1, ∞)` covers
    /// that point, so only the read's own committed-point filter keeps it out.
    /// Control: the committed row answers at the same pin.
    #[tokio::test]
    async fn committed_pin_above_the_working_band_reaches_no_overlay() {
        let (storage, committed, overlay) = overlay_corpus().await;
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));
        let above = format!("snapshot:{}", Snapshot::committed(2).unwrap().value());

        let reached = server.run_node_full(params(&overlay, &above)).await;
        let rendered = format!("{reached:?}");
        assert!(
            matches!(
                reached,
                Err(crate::tools::search::ToolError::Storage(
                    hylla_storage::StorageError::NodeNotFound { .. }
                ))
            ),
            "a committed pin must find no overlay row: {rendered}"
        );

        let out = server
            .run_node_full(params(&committed, &above))
            .await
            .expect("the committed row answers at the same pin");
        assert_eq!(out.name, COMMITTED_SEGMENT);
    }

    /// GUARD: the link tools inherit the refusal through the SAME funnel — this
    /// is the one call `run_graph_nav`/`run_imports_find` make with their own
    /// `params.version_pin`. Driven at the funnel because both link bodies are
    /// private to `tools::link` and unreachable from here.
    #[tokio::test]
    async fn link_tool_authority_call_inherits_the_refusal() {
        let (storage, _committed, _overlay) = overlay_corpus().await;
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));
        let pin = format!("snapshot:{}", Snapshot::working(1, 1).unwrap().value());

        let err = server
            .resolve_authority(
                art().artifact_id.to_string(),
                art().branch.to_string(),
                Some(&pin),
                None,
            )
            .await
            .expect_err("the shared read funnel refuses a working-band pin");
        assert!(
            format!("{err}").contains("session-scoped"),
            "the link tools' funnel raises the working-band refusal: {err}"
        );
    }

    /// A `version_range` bound is a caller-spelled snapshot too, so a working
    /// value there is refused the same way, naming the range. Control: the
    /// same range with a committed lower bound resolves.
    #[tokio::test]
    async fn working_band_range_bound_is_refused() {
        let (storage, _committed, _overlay) = overlay_corpus().await;
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));
        let working = Snapshot::working(1, 1).unwrap();
        let two = Snapshot::committed(2).unwrap();
        let pin = format!("snapshot:{}", two.value());

        let err = server
            .resolve_authority(
                art().artifact_id.to_string(),
                art().branch.to_string(),
                Some(&pin),
                Some(&format!(
                    "snapshot:{}..snapshot:{}",
                    working.value(),
                    two.value()
                )),
            )
            .await
            .expect_err("a working-band range bound must be refused");
        let expected = WorkingBandPinRefused {
            arg: "version_range",
            pin: working.value(),
            band: 1,
            seq: 1,
        }
        .to_string();
        assert!(
            format!("{err}").contains(&expected),
            "the refusal names the range bound: {err}"
        );

        let one = Snapshot::committed(1).unwrap();
        server
            .resolve_authority(
                art().artifact_id.to_string(),
                art().branch.to_string(),
                Some(&pin),
                Some(&format!(
                    "snapshot:{}..snapshot:{}",
                    one.value(),
                    two.value()
                )),
            )
            .await
            .expect("a committed range resolves");
    }

    /// GUARD: a LEGACY raw band-0 row reports `is_working()` by the same modulo
    /// yet is ordinary committed content — refusing it would deny readable
    /// history, so the gate's `value >= SCALE` half is load-bearing.
    #[tokio::test]
    async fn legacy_sub_scale_pin_is_not_refused() {
        let (storage, _committed, _overlay) = overlay_corpus().await;
        let server = HyllaServer::new(ScopeBinding::unrestricted(), Arc::new(storage));

        let err = server
            .resolve_authority(
                art().artifact_id.to_string(),
                art().branch.to_string(),
                Some("snapshot:7"),
                None,
            )
            .await
            .err();
        assert!(
            err.is_none(),
            "a legacy band-0 pin must resolve, not hit the working-band gate: {err:?}"
        );
    }
}
