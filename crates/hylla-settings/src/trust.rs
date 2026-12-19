//! The `trusted_paths` repo: the persistent trust gate for GDD/editing
//! (WAVE2 T1).
//!
//! WHY it exists: Hylla-launched agents run headless and can never self-grant
//! filesystem trust. A tool that edits/commits code first asks this table
//! [`SettingsDb::trust_check`]; an [`TrustDecision::Unknown`] answer means the
//! caller MUST refuse upstream (or prompt a human) — trust is only ever created
//! by an explicit [`SettingsDb::trust_set`], the VS-Code-style "do you trust the
//! authors of this folder?" consent. Unknown is NEVER default-coerced to
//! `Trusted`.
//!
//! Path model — canonical-absolute, LEXICAL only:
//! - Every stored/queried path is made absolute and lexically normalized
//!   ([`normalize_abs`]): `.` dropped, `..` popped component-wise, no filesystem
//!   or symlink resolution. Store-time and check-time apply the SAME rule, so a
//!   decision recorded for `/a/b` matches a query of `/a/./c/../b` without ever
//!   touching disk (decisions must be recordable for paths that don't exist yet,
//!   e.g. a repo about to be cloned).
//! - A RELATIVE input is a hard [`SettingsError::RelativeTrustPath`]: resolving
//!   it against an agent's `cwd` would silently move the trust anchor.
//! - A path that normalizes to the filesystem ROOT (`/`, `/..`, `/a/..`) is a
//!   hard [`SettingsError::TrustPathTooBroad`] on both `trust_set` and
//!   `trust_check` — a root decision would blanket the whole machine (A6).
//!
//! Symlink / enforcement-point contract (A4):
//! - Matching is purely LEXICAL — a symlink stored or queried inside a trusted
//!   dir resolves `Trusted` by string prefix even if its real target lives
//!   outside the tree (see `symlink_inside_trusted_is_lexically_trusted`). This
//!   crate deliberately never touches disk. Therefore ANY caller gating actual
//!   filesystem access MUST `std::fs::canonicalize` an existing path (resolving
//!   symlinks + `..`) BEFORE handing it to [`SettingsDb::trust_check`]; T2's
//!   access-gate layer owns that step. Skipping it lets a symlink
//!   escape the trusted subtree.
//!
//! Coverage — longest-ancestor-prefix wins (ASYMMETRIC case rule, A3):
//! - A `dir`/`repo` decision covers itself and every descendant path. Both
//!   `kind`s cover their subtree identically; `repo` is UX metadata (a VCS root)
//!   only — it does NOT stop at any inner boundary.
//! - [`TrustDecision`] for a query = the decision of the DEEPEST stored path
//!   that is an ancestor-or-equal of it. So a deeper `denied` overrides a
//!   shallower `trusted` (carve a denied hole inside a trusted tree) and vice
//!   versa. No ancestor at all → [`TrustDecision::Unknown`].
//! - Ancestor matching is CASE-ASYMMETRIC and Unicode-aware. BOTH sides
//!   first NFC-normalize each path component (APFS stores names decomposed/NFD;
//!   composed NFC is the stable key so an NFD query cannot escape an NFC-stored
//!   prefix). THEN: a stored `denied` prefix matches under Unicode case-fold
//!   ([`focaccia::CaseFold::Full`] `case_eq`, per component), a stored `trusted`
//!   prefix matches BYTE-EXACT (post-NFC). Rationale: on a case-insensitive
//!   filesystem (macOS/APFS, Windows) `/w/SECRET` and `/w/secret` are the SAME
//!   directory, so a denied secret must deny every case/normalization variant (a
//!   false-deny is the safe failure); a trusted prefix that only variant-matched
//!   must NOT grant trust (a false-trust is an authority hole). On a
//!   case-sensitive filesystem (Linux) the two names are different dirs, so
//!   fold-denying the variant is an accepted over-denial. On an equal-depth tie
//!   between a fold-`denied` and an exact `trusted` ancestor, `denied` wins
//!   (false-deny safe).
//!
//! Residual accepted trades:
//! - `focaccia` 2.0.0 exposes ONLY FULL Unicode folding (no simple-fold API), so
//!   `ß`↔`ss` DOES fold on the denied side (full mapping `ß`→`ss`): a denied
//!   `.../ss` also denies a `.../ß` sibling. That is an over-deny (false-deny =
//!   safe), and on mainstream filesystems `ß` and `ss` name DIFFERENT
//!   directories so there is no same-dir authority hole either way.
//! - `İ` (U+0130) folds to `i` + combining dot (U+0307) under full folding, NOT
//!   to plain ASCII `i`, so `İ`↔`i` is NOT folded — again different dir names on
//!   APFS/NTFS, no hole. If a future filesystem folds these, revisit this trade.

use std::future::Future;

use camino::{Utf8Component, Utf8Path, Utf8PathBuf};
use focaccia::CaseFold;
use time::OffsetDateTime;
use unicode_normalization::UnicodeNormalization;

use crate::db::{Query, Row, Value};
use crate::retry::{
    count_returned_with_lock_retry, execute_with_lock_retry, run_in_turn_with_lock_retry,
};
use crate::util::{self, Listing};
use crate::{SealDriverError, SettingsDb, SettingsError};

/// Coarse classification of a trusted path. Both variants cover their whole
/// subtree; the distinction is metadata for UX (badge a repo differently), NOT
/// a coverage difference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustKind {
    /// A plain directory subtree.
    Dir,
    /// A VCS repository root. Covers its subtree exactly like [`TrustKind::Dir`].
    Repo,
}

impl TrustKind {
    /// On-disk `kind` token.
    pub(crate) fn as_str(self) -> &'static str {
        match self {
            TrustKind::Dir => "dir",
            TrustKind::Repo => "repo",
        }
    }

    /// Reconstructs from the stored token; an unknown token = corruption (this
    /// crate + the DB `CHECK` are the sole writers).
    pub(crate) fn from_stored(s: &str) -> Result<Self, SettingsError> {
        match s {
            "dir" => Ok(TrustKind::Dir),
            "repo" => Ok(TrustKind::Repo),
            other => Err(SettingsError::CorruptRow(format!(
                "trusted_paths.kind has unknown value {other:?}"
            ))),
        }
    }
}

/// The outcome of a trust lookup, and the decision a caller records.
///
/// `Trusted`/`Denied` persist; [`TrustDecision::Unknown`] is a lookup-only
/// sentinel for "no matching ancestor" and cannot be stored
/// ([`SettingsError::UnknownTrustDecision`]) — it must never be coerced to
/// `Trusted`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrustDecision {
    /// The path (or an ancestor) is explicitly trusted.
    Trusted,
    /// The path (or an ancestor) is explicitly denied.
    Denied,
    /// No stored ancestor covers the path — refuse upstream / ask a human.
    Unknown,
}

impl TrustDecision {
    /// On-disk `decision` token for a STORABLE decision; `Unknown` yields the
    /// typed rejection its caller turns into [`SettingsError::UnknownTrustDecision`].
    fn as_stored_str(self) -> Option<&'static str> {
        match self {
            TrustDecision::Trusted => Some("trusted"),
            TrustDecision::Denied => Some("denied"),
            TrustDecision::Unknown => None,
        }
    }

    /// Reconstructs from the stored token (`Unknown` is never stored).
    fn from_stored(s: &str) -> Result<Self, SettingsError> {
        match s {
            "trusted" => Ok(TrustDecision::Trusted),
            "denied" => Ok(TrustDecision::Denied),
            other => Err(SettingsError::CorruptRow(format!(
                "trusted_paths.decision has unknown value {other:?}"
            ))),
        }
    }
}

/// One `trusted_paths` row: a canonical-absolute path with its kind + decision.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrustedPath {
    /// Canonical-absolute path (lexically normalized; see [`normalize_abs`]).
    pub path: Utf8PathBuf,
    /// Directory vs repo (coverage-identical; metadata).
    pub kind: TrustKind,
    /// The stored decision — always `Trusted` or `Denied`, never `Unknown`.
    pub decision: TrustDecision,
    /// The artifact this trusted ROOT is bound to (D4c target-binding, v5 schema).
    /// `None` = not yet bound (a TOFU-eligible root, or any `denied` row — a
    /// deny is never bound). A `Some` value is set by [`SettingsDb::trust_bind`]
    /// (explicit or first-write TOFU) and is compared `artifact_id`-only —
    /// branch is deliberately OUT of the binding key.
    pub artifact_id: Option<String>,
    /// Count of IN-FLIGHT first-write reservations pinning this root (F2). `0`
    /// in steady state; a `> 0` value seen after a crash is a STALE reserve.
    /// NOT auto-cleared at open (that would clobber a live cross-process ref, sol
    /// r3 finding 1) — it stays conservative-safe (blocks unbind, binding kept)
    /// and DIAGNOSABLE via [`SettingsDb::trust_list`], cleared only by the
    /// explicit [`SettingsDb::trust_repair_stale_reserves`] operator repair.
    pub reserve_refs: i64,
    /// `true` once ANY leg DURABLY wrote under this root: the permanent TOFU pin
    /// that survives a `reserve_refs`-hits-0 release AND the explicit repair.
    /// Exposed alongside `reserve_refs` so a durable pin is distinguishable from a
    /// stale in-flight ref on the read surface.
    pub bound_durable: bool,
    /// When the decision was recorded (UTC).
    pub decided_at: OffsetDateTime,
}

/// The outcome of a WON first-write reserve ([`SettingsDb::trust_acquire_first_write`],
/// F2). A rival lockout is NOT expressed here — that is a fail-loud
/// [`SettingsError::TrustReserveLost`]; `Acquired` means this caller now HOLDS a
/// reference on the root (its `reserve_refs` was bumped) and OWES a matching
/// release ([`SettingsDb::trust_release_write`]) or durable settle
/// ([`SettingsDb::trust_settle_durable`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Acquired {
    /// `true` iff THIS call performed the initial TOFU bind (the root was
    /// `artifact_id IS NULL` and is now pinned to the requester with
    /// `reserve_refs = 1`); `false` = the root was already pinned to the SAME
    /// artifact and this call merely bumped `reserve_refs` (a concurrent
    /// same-artifact leg — the sol-counterexample co-holder that MUST now keep
    /// the binding alive rather than proceed pin-less).
    pub first: bool,
}

/// The trust+binding answer for a write path (D4c): trusted-and-what-it's-bound-to,
/// denied, or unknown. The GDD trust gate branches on this to enforce the
/// TOFU/explicit artifact binding on top of the plain trusted/denied decision —
/// a trusted root bound to artifact A must REFUSE a write claiming artifact B
/// (the AF22/MAJOR-3 counterexample), while a trusted-but-unbound root records
/// the first requested artifact (first-write-wins) and proceeds.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TrustBinding {
    /// The path resolves `Trusted` via `root` (the deepest matching trusted
    /// ancestor); `bound_artifact` is the artifact that root is pinned to, or
    /// `None` when it has never been bound (TOFU-eligible).
    Trusted {
        /// The canonical stored trusted root that matched (the TOFU bind target).
        root: Utf8PathBuf,
        /// The pinned `artifact_id`, or `None` when unbound.
        bound_artifact: Option<String>,
    },
    /// The path resolves `Denied` (deepest ancestor is a deny) — never bound.
    Denied,
    /// No stored ancestor covers the path — refuse upstream / ask a human.
    Unknown,
}

/// Retry cap for [`SettingsDb::trust_acquire_first_write`]'s
/// transient-window loop. Each attempt independently wins with ~99.5% odds
/// under observed 2-leg churn, so 16 makes a spurious exhaustion
/// (`0.005^16`) astronomically unlikely while still bounding a pathological
/// livelock (fail-loud, never an unbounded spin).
const RESERVE_ACQUIRE_MAX_ATTEMPTS: usize = 16;

impl SettingsDb {
    /// Records `decision` for `path` (upsert on the canonical path), stamping
    /// `decided_at = now()`.
    ///
    /// # Errors
    /// [`SettingsError::RelativeTrustPath`] if `path` is relative;
    /// [`SettingsError::TrustPathTooBroad`] if `path` normalizes to root;
    /// [`SettingsError::UnknownTrustDecision`] if `decision` is
    /// [`TrustDecision::Unknown`]; timestamp/driver failures otherwise.
    pub async fn trust_set(
        &self,
        path: impl AsRef<Utf8Path>,
        kind: TrustKind,
        decision: TrustDecision,
    ) -> Result<(), SettingsError> {
        self.trust_set_with_retry_observer(path, kind, decision, |_| std::future::ready(()))
            .await
    }

    async fn trust_set_with_retry_observer<OnRetry, RetryFuture>(
        &self,
        path: impl AsRef<Utf8Path>,
        kind: TrustKind,
        decision: TrustDecision,
        on_retry: OnRetry,
    ) -> Result<(), SettingsError>
    where
        OnRetry: FnMut(u32) -> RetryFuture,
        RetryFuture: Future<Output = ()>,
    {
        let canon = normalize_abs_gated(path.as_ref())?;
        let decision_str =
            decision
                .as_stored_str()
                .ok_or_else(|| SettingsError::UnknownTrustDecision {
                    path: canon.to_string(),
                })?;
        let now = util::now_rfc3339()?;
        // Bound once and cloned per attempt: the retry re-executes the same
        // statement, so the values must outlive a single call.
        let params = vec![
            Value::Text(canon.to_string()),
            Value::Text(kind.as_str().to_string()),
            Value::Text(decision_str.to_string()),
            Value::Text(now),
        ];
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "INSERT INTO trusted_paths (path, kind, decision, decided_at)
                     VALUES (?1, ?2, ?3, ?4)
                     ON CONFLICT(path) DO UPDATE SET
                        kind = excluded.kind, decision = excluded.decision,
                        decided_at = excluded.decided_at",
                    params.clone(),
                )
            },
            on_retry,
        )
        .await?;
        Ok(())
    }

    /// Removes the decision recorded for `path` (matched on the canonical
    /// form); returns `true` iff a row existed.
    ///
    /// # Errors
    /// [`SettingsError::RelativeTrustPath`] if `path` is relative; driver
    /// failures otherwise.
    pub async fn trust_revoke(&self, path: impl AsRef<Utf8Path>) -> Result<bool, SettingsError> {
        let canon = normalize_abs(path.as_ref())?;
        let params = vec![Value::Text(canon.to_string())];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "DELETE FROM trusted_paths WHERE path = ?1 RETURNING path",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// Lists trust decisions ordered by path. Drains by default; an explicit
    /// limit truncates and reports it (no silent caps).
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn trust_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<TrustedPath>, SettingsError> {
        util::list_drained(
            self.conn(),
            "SELECT path, kind, decision, artifact_id, reserve_refs, bound_durable, decided_at \
             FROM trusted_paths ORDER BY path",
            limit,
            row_to_trusted,
        )
        .await
    }

    /// EXPLICIT (manual) bind of `artifact_id` to the TRUSTED root stored at
    /// `path` (D4c target-binding). UNCONDITIONAL UPDATE keyed on the canonical
    /// path AND `decision = 'trusted'`: a `denied` row is never bound, and a
    /// missing/denied path is a `false` return (no row updated), never an error.
    /// Branch is deliberately absent: the binding key is `artifact_id` alone.
    ///
    /// This is the MANUAL surface (an operator/FE re-pointing a root): it MAY
    /// OVERWRITE an existing binding — re-running it is exactly how a root is
    /// re-bound (unbind = re-run `trust_bind`). It also marks the pin DURABLE
    /// (`bound_durable = 1`): an operator bind is a permanent claim, so a later
    /// failed reserve's refcount-hits-0 release can never un-bind it (F2). TOFU
    /// does NOT use this: automatic first-write binding goes through
    /// [`SettingsDb::trust_acquire_first_write`], which never overwrites an
    /// already-bound root.
    ///
    /// # Errors
    /// [`SettingsError::RelativeTrustPath`]/[`SettingsError::TrustPathTooBroad`]
    /// on a bad `path`; driver failures otherwise.
    pub async fn trust_bind(
        &self,
        path: impl AsRef<Utf8Path>,
        artifact_id: &str,
    ) -> Result<bool, SettingsError> {
        let canon = normalize_abs_gated(path.as_ref())?;
        let params = vec![
            Value::Text(canon.to_string()),
            Value::Text(artifact_id.to_string()),
        ];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "UPDATE trusted_paths SET artifact_id = ?2, bound_durable = 1
                     WHERE path = ?1 AND decision = 'trusted'
                     RETURNING path",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(affected > 0)
    }

    /// REFCOUNTED first-write reserve (F2, sol r2 finding-2). Claims a hold on
    /// the trusted root at `path` for `artifact_id`:
    /// - UNBOUND (`artifact_id IS NULL`) → bind + `reserve_refs = 1`,
    ///   `Acquired { first: true }` (the TOFU winner);
    /// - bound to the SAME artifact → `reserve_refs += 1`,
    ///   `Acquired { first: false }` (a concurrent same-artifact co-holder —
    ///   this is the sol counterexample fix: the CAS "loser" no longer proceeds
    ///   pin-less, it HOLDS a ref so a co-holder's later release cannot strand
    ///   it);
    /// - bound to a DIFFERENT artifact →
    ///   [`SettingsError::TrustReserveLost`] `{ bound: Some(other) }` (rival
    ///   lockout, mapped upstream to a `trust_binding_mismatch`);
    /// - no longer trusted (revoked/denied/vanished in the window) →
    ///   `TrustReserveLost { bound: None }` (the caller re-reads the effective
    ///   decision to report `Denied` vs `Unknown`).
    ///
    /// ONE OPERATION ON THIS HANDLE, NOT an explicit transaction. The CAS, the
    /// bump and the classify re-read run on one turn, so no other caller of
    /// this handle runs a statement between them: taking a turn per statement
    /// let a co-holder's release land between this acquire's bump and its
    /// re-read on every attempt in rotation, and the acquire then lost a root
    /// it was entitled to. Each `UPDATE` is still one atomic statement, so the
    /// bind CAS (`artifact_id IS NULL`) and the same-artifact bump each apply as
    /// a single read-modify-write against a rival on ANOTHER connection too.
    ///
    /// BOUNDED RETRY: another PROCESS can still write between the three
    /// statements, so a same-artifact RELEASE there can NULL the binding
    /// between our bump-miss and the re-read — a TRANSIENT window in which the
    /// root is still trusted and CLAIMABLE (either unbound again, or freshly
    /// re-bound to US). Failing that window would be a SPURIOUS
    /// `TrustReserveLost` on a genuinely trusted root. So we RETRY the whole
    /// acquire on a trusted+claimable classify; only a PERSISTENT rival
    /// (trusted, bound to a DIFFERENT artifact) or a genuine loss of trust
    /// (denied/vanished) is fail-loud. [`RESERVE_ACQUIRE_MAX_ATTEMPTS`] caps a
    /// pathological-churn livelock; exhaustion surfaces `bound: None` (never a
    /// wrongful bind).
    ///
    /// # Errors
    /// [`SettingsError::RelativeTrustPath`]/[`SettingsError::TrustPathTooBroad`]
    /// on a bad `path`; [`SettingsError::TrustReserveLost`] on a rival/revoked
    /// root; driver failures otherwise.
    pub async fn trust_acquire_first_write(
        &self,
        path: impl AsRef<Utf8Path>,
        artifact_id: &str,
    ) -> Result<Acquired, SettingsError> {
        self.trust_acquire_first_write_with_retry_observer(path, artifact_id, |_| ())
            .await
    }

    /// `on_retry` is threaded into ALL THREE executors and across every
    /// iteration: the budget is shared, so an observer wired to only one
    /// statement would report nothing for a contention the other two met.
    async fn trust_acquire_first_write_with_retry_observer<OnRetry>(
        &self,
        path: impl AsRef<Utf8Path>,
        artifact_id: &str,
        on_retry: OnRetry,
    ) -> Result<Acquired, SettingsError>
    where
        OnRetry: FnMut(u32) + Send + 'static,
    {
        let root = normalize_abs_gated(path.as_ref())?.to_string();
        let requested = artifact_id.to_owned();
        self.conn()
            .with_conn(move |conn| acquire_first_write(conn, root, requested, on_retry))
            .await
    }

    /// RELEASES an in-flight first-write reserve after a PRE-durable-mutation
    /// failure (F2). Two per-statement-atomic `UPDATE`s decrement `reserve_refs`
    /// for the root pinned to `artifact_id`, then null the binding ONLY when the
    /// count hits 0 AND the root is not yet `bound_durable`:
    /// - `reserve_refs > 0` decrements; a co-holder keeps the binding alive
    ///   (`reserve_refs` still `> 0`) — the sol-counterexample guarantee;
    /// - hitting 0 unbinds ONLY a non-durable root — a root some leg already
    ///   DURABLY wrote under (`bound_durable = 1`) stays pinned even at
    ///   `reserve_refs = 0` (the permanent TOFU pin);
    /// - a release with NO live ref to consume (unbound / other artifact /
    ///   `reserve_refs = 0`) is a fail-loud
    ///   [`SettingsError::TrustReleaseNotHeld`]. NOTE: the refcount carries no
    ///   HOLDER IDENTITY, so this catches a double-release only when NO co-holder
    ///   exists — with a co-holder present a buggy double-release silently
    ///   consumes the co-holder's ref (returns `Ok`) and the HONEST co-holder's
    ///   later release is the one that errors. Per-holder tokens are out of scope
    ///   (the coordinator issues balanced acquire/release pairs); this guard is a
    ///   refcount-underflow floor, not a per-leg accounting audit.
    ///
    /// # Errors
    /// [`SettingsError::RelativeTrustPath`]/[`SettingsError::TrustPathTooBroad`]
    /// on a bad `path`; [`SettingsError::TrustReleaseNotHeld`] on a non-held
    /// release; driver failures otherwise.
    pub async fn trust_release_write(
        &self,
        path: impl AsRef<Utf8Path>,
        artifact_id: &str,
    ) -> Result<(), SettingsError> {
        let canon = normalize_abs_gated(path.as_ref())?;
        // Two per-statement-atomic UPDATEs, as in
        // [`Self::trust_acquire_first_write`]. The
        // decrement is a guarded RMW; the conditional unbind re-tests
        // `reserve_refs = 0` at APPLY time, so a concurrent same-artifact bump
        // landing between the two statements (a fresh co-holder) keeps the
        // binding alive — the unbind simply matches no row.
        let params = vec![
            Value::Text(canon.to_string()),
            Value::Text(artifact_id.to_string()),
        ];
        let dec = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "UPDATE trusted_paths SET reserve_refs = reserve_refs - 1
                     WHERE path = ?1 AND decision = 'trusted' AND artifact_id = ?2
                       AND reserve_refs > 0
                     RETURNING reserve_refs",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        if dec != 1 {
            // Nothing to decrement = not our reservation. Fail loud so a
            // double-settle / double-release surfaces as a bug.
            return Err(SettingsError::TrustReleaseNotHeld {
                path: canon.to_string(),
                artifact: artifact_id.to_string(),
            });
        }
        // Unbind ONLY a non-durable root whose last in-flight ref just cleared.
        execute_with_lock_retry(
            || {
                self.conn().execute(
                    "UPDATE trusted_paths SET artifact_id = NULL
                     WHERE path = ?1 AND decision = 'trusted' AND artifact_id = ?2
                       AND reserve_refs = 0 AND bound_durable = 0",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        Ok(())
    }

    /// PROMOTES an in-flight reserve to the PERMANENT TOFU pin after a leg
    /// DURABLY mutated under the root (F2 retain-on-durable-mutation). A single
    /// atomic `UPDATE` sets `bound_durable = 1` (so no later release can ever
    /// unbind the root) AND consumes this leg's in-flight ref (`reserve_refs -=
    /// 1`), so `reserve_refs` still returns cleanly to 0 in
    /// normal operation (a `> 0` row after a crash is visible via
    /// [`SettingsDb::trust_list`] and cleared by the explicit
    /// [`SettingsDb::trust_repair_stale_reserves`] operator repair).
    /// The binding STAYS even once `reserve_refs` reaches 0 — that is the whole
    /// point of the durable flag: the first durable write is a permanent claim,
    /// independent of the refcount. A `> 0` row after a crash is visible via
    /// [`SettingsDb::trust_list`] and cleared by the explicit
    /// [`SettingsDb::trust_repair_stale_reserves`] operator repair (no boot
    /// auto-reap — sol r3 finding 1). A settle with NO live ref to consume
    /// (`reserve_refs = 0` / other artifact / unbound) is a fail-loud
    /// [`SettingsError::TrustReleaseNotHeld`]. As with
    /// [`SettingsDb::trust_release_write`], the refcount has no holder identity:
    /// a double-settle is caught only when no co-holder exists; with a co-holder
    /// present it silently consumes that co-holder's ref and the honest leg's
    /// later settle errors instead (refcount-underflow floor, not per-leg audit).
    ///
    /// # Errors
    /// [`SettingsError::RelativeTrustPath`]/[`SettingsError::TrustPathTooBroad`]
    /// on a bad `path`; [`SettingsError::TrustReleaseNotHeld`] on a non-held
    /// settle; driver failures otherwise.
    pub async fn trust_settle_durable(
        &self,
        path: impl AsRef<Utf8Path>,
        artifact_id: &str,
    ) -> Result<(), SettingsError> {
        let canon = normalize_abs_gated(path.as_ref())?;
        let params = vec![
            Value::Text(canon.to_string()),
            Value::Text(artifact_id.to_string()),
        ];
        let affected = count_returned_with_lock_retry(
            || {
                self.conn().query(
                    "UPDATE trusted_paths SET bound_durable = 1, reserve_refs = reserve_refs - 1
                     WHERE path = ?1 AND decision = 'trusted' AND artifact_id = ?2
                       AND reserve_refs > 0
                     RETURNING reserve_refs",
                    params.clone(),
                )
            },
            |_| std::future::ready(()),
        )
        .await?;
        if affected != 1 {
            return Err(SettingsError::TrustReleaseNotHeld {
                path: canon.to_string(),
                artifact: artifact_id.to_string(),
            });
        }
        Ok(())
    }

    /// EXPLICIT operator repair of crash-stale first-write reserves (sol r3
    /// finding 1). Clears every `reserve_refs > 0` row, unbinding a NON-durable
    /// root (a rival can re-TOFU) while KEEPING a `bound_durable = 1` pin (a real
    /// prior write). Returns the number of rows cleared.
    ///
    /// This is CALLER-INITIATED (`hylla trust repair`), NOT run at open: the boot
    /// auto-reap was removed because `settings.db` is NOT single-process — a
    /// concurrent open would clobber a LIVE holder's in-flight ref. Invoking this
    /// is the operator's assertion that no live GDD/serve holder exists; a stale
    /// ref meanwhile stays conservative-safe (blocks unbind, binding retained) and
    /// visible via [`SettingsDb::trust_list`].
    ///
    /// # Errors
    /// Driver failures.
    pub async fn trust_repair_stale_reserves(&self) -> Result<u64, SettingsError> {
        crate::migrate::repair_stale_reserves(self.conn()).await
    }

    /// Resolves the effective [`TrustBinding`] for `path` (D4c): the plain
    /// [`SettingsDb::trust_check`] decision PLUS, when `Trusted`, the matched
    /// root and the artifact it is bound to. The GDD trust gate uses this to
    /// enforce the artifact binding on top of the trusted/denied decision.
    ///
    /// # Errors
    /// Same as [`SettingsDb::trust_check`].
    pub async fn trust_binding(
        &self,
        path: impl AsRef<Utf8Path>,
    ) -> Result<TrustBinding, SettingsError> {
        Ok(match self.resolve_winner(path.as_ref()).await? {
            None => TrustBinding::Unknown,
            Some(tp) => match tp.decision {
                TrustDecision::Trusted => TrustBinding::Trusted {
                    root: tp.path,
                    bound_artifact: tp.artifact_id,
                },
                // `Denied` never bound; `Unknown` is never stored (defensive).
                TrustDecision::Denied | TrustDecision::Unknown => TrustBinding::Denied,
            },
        })
    }

    /// Resolves the effective [`TrustDecision`] for `path`: the decision of the
    /// DEEPEST stored ancestor-or-equal path. No ancestor → `Unknown` (never
    /// coerced to `Trusted`).
    ///
    /// Drains the full table (trust sets are inherently small; no silent cap)
    /// and picks the longest matching prefix in-process — a deeper `denied`
    /// beats a shallower `trusted` and vice versa.
    ///
    /// # Errors
    /// [`SettingsError::RelativeTrustPath`] if `path` is relative;
    /// [`SettingsError::TrustPathTooBroad`] if `path` normalizes to root;
    /// reconstruction/driver failures otherwise.
    pub async fn trust_check(
        &self,
        path: impl AsRef<Utf8Path>,
    ) -> Result<TrustDecision, SettingsError> {
        Ok(self
            .resolve_winner(path.as_ref())
            .await?
            .map(|tp| tp.decision)
            .unwrap_or(TrustDecision::Unknown))
    }

    /// The shared deepest-ancestor resolver behind [`SettingsDb::trust_check`]
    /// and [`SettingsDb::trust_binding`]: returns the FULL winning
    /// [`TrustedPath`] row (so binding callers see its `path` + `artifact_id`),
    /// or `None` when no ancestor covers `path`.
    ///
    /// Drains the full table (trust sets are inherently small; no silent cap)
    /// and picks the longest matching prefix in-process. Deepest ancestor-or-equal
    /// wins; depth = component count. Matching is case-ASYMMETRIC (A3) +
    /// NFC-normalized: `denied` matches under Unicode full case-fold (a
    /// case/normalization variant still denies — false-deny safe), `trusted`
    /// matches BYTE-EXACT post-NFC (a case variant grants NOTHING — false-trust =
    /// authority hole). On an equal-depth tie, `denied` wins (also false-deny safe).
    ///
    /// # Errors
    /// [`SettingsError::RelativeTrustPath`] if `path` is relative;
    /// [`SettingsError::TrustPathTooBroad`] if `path` normalizes to root;
    /// reconstruction/driver failures otherwise.
    async fn resolve_winner(&self, path: &Utf8Path) -> Result<Option<TrustedPath>, SettingsError> {
        let query = normalize_abs_gated(path)?;
        let rows = self.trust_list(None).await?;
        let mut best: Option<TrustedPath> = None;
        for tp in rows.items {
            let matched = match tp.decision {
                TrustDecision::Denied => is_ancestor_ci(&tp.path, &query),
                TrustDecision::Trusted => is_ancestor_exact(&tp.path, &query),
                // Never stored (trust_set rejects it); defensive no-match.
                TrustDecision::Unknown => false,
            };
            if !matched {
                continue;
            }
            let depth = tp.path.components().count();
            let wins = match &best {
                None => true,
                Some(cur) => {
                    let d = cur.path.components().count();
                    depth > d
                        || (depth == d
                            && tp.decision == TrustDecision::Denied
                            && cur.decision == TrustDecision::Trusted)
                }
            };
            if wins {
                best = Some(tp);
            }
        }
        Ok(best)
    }
}

/// NFC-normalizes one path component. APFS stores names decomposed
/// (NFD); composing to NFC gives both stored-prefix and query a single stable
/// key so a decomposed query cannot escape a composed denied prefix (or vice
/// versa). Cheap: trust sets are tiny and folded per lookup.
fn nfc(seg: &str) -> String {
    seg.nfc().collect()
}

/// [`SettingsDb::trust_acquire_first_write`] on the handle's connection, inside
/// its one turn.
///
/// Each statement runs through the shared lock retry: a rival writer on the
/// FILE is contention, and must reach the caller as the bounded busy budget
/// rather than as a fault or as a rival BINDING.
/// WHAT IT COSTS: every budget waits, so a contended acquire in this loop can
/// take up to ~3 s before answering (16 iterations × 3 budgets × 63 ms of
/// capped backoff) where a bare statement failed at once. That ceiling is the
/// price of not losing a write to a lock that clears.
fn acquire_first_write<OnRetry>(
    conn: &rusqlite::Connection,
    root: String,
    requested: String,
    mut on_retry: OnRetry,
) -> Result<Acquired, SettingsError>
where
    OnRetry: FnMut(u32),
{
    let claim = || [Value::Text(root.clone()), Value::Text(requested.clone())];
    for _ in 0..RESERVE_ACQUIRE_MAX_ATTEMPTS {
        // TOFU bind: claim the still-unbound trusted root (atomic CAS).
        let bound = run_in_turn_with_lock_retry(
            || {
                conn.query(
                    "UPDATE trusted_paths SET artifact_id = ?2, reserve_refs = 1
                     WHERE path = ?1 AND decision = 'trusted' AND artifact_id IS NULL
                     RETURNING reserve_refs",
                    claim(),
                )
            },
            &mut on_retry,
        )?
        .len();
        if bound == 1 {
            return Ok(Acquired { first: true });
        }
        // Same-artifact co-holder: bump the in-flight refcount (atomic RMW).
        let bumped = run_in_turn_with_lock_retry(
            || {
                conn.query(
                    "UPDATE trusted_paths SET reserve_refs = reserve_refs + 1
                     WHERE path = ?1 AND decision = 'trusted' AND artifact_id = ?2
                     RETURNING reserve_refs",
                    claim(),
                )
            },
            &mut on_retry,
        )?
        .len();
        if bumped == 1 {
            return Ok(Acquired { first: false });
        }
        // Both clauses missed → classify the row's LIVE decision + binding.
        // `path` is the table's PRIMARY KEY, so a second row cannot exist and
        // the first row is the whole answer.
        let classified = run_in_turn_with_lock_retry(
            || {
                conn.query(
                    "SELECT decision, artifact_id FROM trusted_paths WHERE path = ?1",
                    [Value::Text(root.clone())],
                )
            },
            &mut on_retry,
        )?
        .next();
        let lost = |bound: Option<String>| SettingsError::TrustReserveLost {
            root: root.clone(),
            bound,
            requested: requested.clone(),
        };
        let Some(row) = classified else {
            return Err(lost(None));
        };
        let decision: String = row.get(0).seal()?;
        let artifact: Option<String> = row.get(1).seal()?;
        match (decision.as_str(), artifact) {
            // TRUSTED, pinned to a DIFFERENT artifact = genuine rival.
            ("trusted", Some(other)) if other != requested => return Err(lost(Some(other))),
            // TRUSTED and CLAIMABLE (unbound, or re-bound to US by a racing
            // co-holder in another process): our CAS/bump lost to a transient
            // release-nulls-binding window — retry, we can still win.
            ("trusted", _) => {}
            // No longer trusted for us (denied / vanished) = real loss.
            _ => return Err(lost(None)),
        }
    }
    // Retries exhausted under relentless same-artifact churn from another
    // process: the root stayed trusted+claimable but every CAS/bump lost. Fail
    // loud (never a wrongful bind); the caller re-reads the effective decision.
    Err(SettingsError::TrustReserveLost {
        root,
        bound: None,
        requested,
    })
}

/// Component-wise ancestor-or-equal test: `prefix` covers `query` iff every
/// `prefix` component matches the aligned `query` component under `cmp` (a
/// longer `query` = descendant). `cmp` owns the NFC + case policy, keeping the
/// walk identical for the trusted (exact) and denied (fold) variants.
fn is_ancestor_by(prefix: &Utf8Path, query: &Utf8Path, cmp: impl Fn(&str, &str) -> bool) -> bool {
    let mut q = query.components();
    for pc in prefix.components() {
        match q.next() {
            Some(qc) if cmp(pc.as_str(), qc.as_str()) => {}
            _ => return false,
        }
    }
    true
}

/// Ancestor-or-equal test for DENIED prefixes (A3): NFC-normalize each
/// component, then compare under Unicode FULL case-fold
/// ([`focaccia::CaseFold::Full`]). So a denied secret dir referenced with a
/// different case OR normalization form on a case-insensitive filesystem STILL
/// denies (final-sigma `ς`/`σ`, Kelvin `K`, etc. all fold). Over-denies on the
/// false-deny-safe side; `trusted` deliberately uses [`is_ancestor_exact`]
/// instead so a variant can never grant trust.
fn is_ancestor_ci(prefix: &Utf8Path, query: &Utf8Path) -> bool {
    is_ancestor_by(prefix, query, |p, q| {
        CaseFold::Full.case_eq(&nfc(p), &nfc(q))
    })
}

/// Ancestor-or-equal test for TRUSTED prefixes (A3): NFC-normalize each
/// component, then require a BYTE-EXACT match. NFC closes the NFD-escape hole
/// (an APFS-decomposed query still matches an NFC-stored trusted prefix) while
/// keeping case/fold variants from ever granting trust (false-trust = hole).
fn is_ancestor_exact(prefix: &Utf8Path, query: &Utf8Path) -> bool {
    is_ancestor_by(prefix, query, |p, q| nfc(p) == nfc(q))
}

/// Lexically normalizes `path` to canonical-absolute form: rejects a relative
/// input, drops `.`, and pops `..` component-wise WITHOUT touching the
/// filesystem (no symlink resolution). Store- and check-time share this so
/// coverage is a pure prefix relation on normalized paths.
///
/// # Errors
/// [`SettingsError::RelativeTrustPath`] if `path` is not absolute.
fn normalize_abs(path: &Utf8Path) -> Result<Utf8PathBuf, SettingsError> {
    if !path.is_absolute() {
        return Err(SettingsError::RelativeTrustPath {
            path: path.to_string(),
        });
    }
    let mut out = Utf8PathBuf::new();
    for comp in path.components() {
        match comp {
            // Root/prefix anchor the absolute path.
            Utf8Component::RootDir | Utf8Component::Prefix(_) => out.push(comp),
            // `.` is a no-op.
            Utf8Component::CurDir => {}
            // `..` pops one normal component; `pop` on the bare root is a
            // no-op, so `/..` stays `/` (never escapes above root).
            Utf8Component::ParentDir => {
                out.pop();
            }
            Utf8Component::Normal(seg) => out.push(seg),
        }
    }
    Ok(out)
}

/// [`normalize_abs`] then reject the filesystem ROOT (A6): a path whose
/// normalized form has no parent (`/`, or anything that pops to it like `/..`,
/// `/a/..`) is [`SettingsError::TrustPathTooBroad`]. The trust-decision entry
/// points ([`SettingsDb::trust_set`]/[`SettingsDb::trust_check`]) gate through
/// here so neither a trust nor a deny can ever anchor at root; `trust_revoke`
/// intentionally does NOT (a root row can never be stored, so removing one is a
/// harmless no-op and needn't fail loud).
pub(crate) fn normalize_abs_gated(path: &Utf8Path) -> Result<Utf8PathBuf, SettingsError> {
    let canon = normalize_abs(path)?;
    // `parent()` is `None` only for the bare root (or a bare prefix); every
    // real trust anchor has at least one `Normal` component.
    if canon.parent().is_none() {
        return Err(SettingsError::TrustPathTooBroad {
            path: canon.to_string(),
        });
    }
    Ok(canon)
}

/// Reconstructs a [`TrustedPath`] from a
/// `(path, kind, decision, artifact_id, reserve_refs, bound_durable, decided_at)`
/// row. `artifact_id` (v5 nullable) is `None` on any pre-v5 / unbound / denied
/// row; `reserve_refs`/`bound_durable` (v6, `NOT NULL DEFAULT`) surface the F2
/// reserve state for diagnosability.
fn row_to_trusted(row: &Row) -> Result<TrustedPath, SettingsError> {
    let path: String = row.get(0).seal()?;
    let kind: String = row.get(1).seal()?;
    let decision: String = row.get(2).seal()?;
    let artifact_id: Option<String> = row.get(3).seal()?;
    let reserve_refs: i64 = row.get(4).seal()?;
    let bound_durable: i64 = row.get(5).seal()?;
    let decided_at: String = row.get(6).seal()?;
    Ok(TrustedPath {
        path: Utf8PathBuf::from(path),
        kind: TrustKind::from_stored(&kind)?,
        decision: TrustDecision::from_stored(&decision)?,
        artifact_id,
        reserve_refs,
        bound_durable: bound_durable != 0,
        decided_at: util::parse_rfc3339(&decided_at)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    use crate::retry::contention::{
        hold_write_lock_forever, open_contending_pair, release_write_lock,
    };

    mod real_wait {
        use super::*;

        /// A contended `trust_set` lands its row only BECAUSE it retried.
        ///
        /// The holder is released from INSIDE `on_retry`, so the observed count is
        /// the oracle: a landed row alone is satisfied by an uncontended first try,
        /// which is what an unbudgeted path would also produce whenever the race is
        /// lost. Ordering the release by the budget removes the race entirely.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn trust_set_retries_a_real_second_connection_lock() {
            let (_dir, holder, contender) = open_contending_pair().await;
            hold_write_lock_forever(&holder).await;

            let retries = std::cell::Cell::new(0_u32);
            contender
                .trust_set_with_retry_observer(
                    "/tmp/contended-trust",
                    TrustKind::Dir,
                    TrustDecision::Trusted,
                    |attempt| {
                        retries.set(retries.get() + 1);
                        let holder = &holder;
                        // Only the FIRST: a second COMMIT on a connection whose
                        // transaction already closed is not a lock error, so it
                        // would panic in the helper and hide the asserted count.
                        async move {
                            if attempt == 1 {
                                release_write_lock(holder).await;
                            }
                        }
                    },
                )
                .await
                .expect("a lock clearing inside the budget must land the decision");

            assert_eq!(retries.get(), 1, "the write must really have met the lock");
            assert_eq!(
                holder
                    .trust_check("/tmp/contended-trust")
                    .await
                    .expect("read back"),
                TrustDecision::Trusted
            );
        }

        /// A contended `trust_acquire_first_write` takes the TOFU bind only BECAUSE
        /// it retried — the arm a classifier that never recovered would still fail.
        ///
        /// The FIRST budgeted statement is the CAS, so that is where the holder is
        /// released and where the single observed retry is spent; the bump and the
        /// classify never run on this path.
        #[tokio::test(flavor = "multi_thread", worker_threads = 2)]
        async fn trust_acquire_first_write_retries_a_real_second_connection_lock() {
            let (_dir, holder, contender) = open_contending_pair().await;
            holder
                .trust_set(
                    "/tmp/clearing-acquire",
                    TrustKind::Dir,
                    TrustDecision::Trusted,
                )
                .await
                .expect("seed the trusted root");
            hold_write_lock_forever(&holder).await;

            let retries = std::sync::Arc::new(std::sync::atomic::AtomicU32::new(0));
            let observed = std::sync::Arc::clone(&retries);
            let rival = holder.clone();
            let acquired = contender
                .trust_acquire_first_write_with_retry_observer(
                    "/tmp/clearing-acquire",
                    "art",
                    move |attempt| {
                        observed.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
                        // Only the FIRST: a second COMMIT on a connection whose
                        // transaction already closed is not a lock error, so it
                        // would panic in the helper and hide the asserted count.
                        if attempt == 1 {
                            // The acquire waits on its turn's own thread, so the
                            // rival is released from it.
                            tokio::runtime::Handle::current().block_on(release_write_lock(&rival));
                        }
                    },
                )
                .await
                .expect("a lock clearing inside the budget must bind the root");

            assert_eq!(
                retries.load(std::sync::atomic::Ordering::SeqCst),
                1,
                "the CAS must really have met the lock"
            );
            assert!(acquired.first, "the winner takes the TOFU bind");
            assert_eq!(
                holder
                    .trust_binding("/tmp/clearing-acquire")
                    .await
                    .expect("read back"),
                TrustBinding::Trusted {
                    root: "/tmp/clearing-acquire".into(),
                    bound_artifact: Some("art".into()),
                }
            );
        }
    }

    /// Descendant of a trusted `dir` resolves `Trusted`; a bare sibling is
    /// `Unknown` (never coerced).
    #[tokio::test]
    async fn descendant_trusted_sibling_unknown() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/home/u/proj", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("set");
        assert_eq!(
            db.trust_check("/home/u/proj/src/lib.rs")
                .await
                .expect("chk"),
            TrustDecision::Trusted
        );
        // Exact path also covered.
        assert_eq!(
            db.trust_check("/home/u/proj").await.expect("chk"),
            TrustDecision::Trusted
        );
        // Sibling and prefix-string-but-not-ancestor both Unknown.
        assert_eq!(
            db.trust_check("/home/u/other").await.expect("chk"),
            TrustDecision::Unknown
        );
        assert_eq!(
            db.trust_check("/home/u/project-x").await.expect("chk"),
            TrustDecision::Unknown
        );
    }

    /// Longest-prefix wins BOTH ways: deeper `denied` carves a hole inside a
    /// shallower `trusted`, and a deeper `trusted` re-opens inside a `denied`.
    #[tokio::test]
    async fn deepest_prefix_overrides_shallower() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/w", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("s1");
        db.trust_set("/w/secret", TrustKind::Dir, TrustDecision::Denied)
            .await
            .expect("s2");
        db.trust_set("/w/secret/ok", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("s3");

        assert_eq!(
            db.trust_check("/w/a/b").await.expect("c"),
            TrustDecision::Trusted
        );
        // deeper denied beats shallower trusted
        assert_eq!(
            db.trust_check("/w/secret/x").await.expect("c"),
            TrustDecision::Denied
        );
        // even-deeper trusted beats the denied hole
        assert_eq!(
            db.trust_check("/w/secret/ok/y").await.expect("c"),
            TrustDecision::Trusted
        );
    }

    /// A `repo` covers its subtree exactly like a `dir` (documented semantics).
    #[tokio::test]
    async fn repo_kind_covers_subtree_like_dir() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/r/repo", TrustKind::Repo, TrustDecision::Trusted)
            .await
            .expect("set");
        assert_eq!(
            db.trust_check("/r/repo/deep/nested/file").await.expect("c"),
            TrustDecision::Trusted
        );
        let listed = db.trust_list(None).await.expect("list");
        assert_eq!(listed.items[0].kind, TrustKind::Repo);
    }

    /// Store- and check-time both normalize: a decision on `/a/b` matches a
    /// noisy `/a/./c/../b/x` query without touching the filesystem.
    #[tokio::test]
    async fn lexical_normalization_matches() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/a/x/../b", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("set");
        // Stored canonical form is /a/b.
        let listed = db.trust_list(None).await.expect("list");
        assert_eq!(listed.items[0].path, Utf8PathBuf::from("/a/b"));
        assert_eq!(
            db.trust_check("/a/./c/../b/x").await.expect("c"),
            TrustDecision::Trusted
        );
    }

    /// Relative input is a hard typed error on every entry point (fail-loud;
    /// no `cwd` coercion).
    #[tokio::test]
    async fn relative_path_rejected_everywhere() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(matches!(
            db.trust_set("rel/path", TrustKind::Dir, TrustDecision::Trusted)
                .await,
            Err(SettingsError::RelativeTrustPath { .. })
        ));
        assert!(matches!(
            db.trust_check("rel/path").await,
            Err(SettingsError::RelativeTrustPath { .. })
        ));
        assert!(matches!(
            db.trust_revoke("rel/path").await,
            Err(SettingsError::RelativeTrustPath { .. })
        ));
    }

    /// `Unknown` can never be persisted.
    #[tokio::test]
    async fn cannot_store_unknown_decision() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(matches!(
            db.trust_set("/x", TrustKind::Dir, TrustDecision::Unknown)
                .await,
            Err(SettingsError::UnknownTrustDecision { .. })
        ));
    }

    /// Upsert overwrites the decision; revoke reports removal then miss.
    #[tokio::test]
    async fn upsert_and_revoke() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/p", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("s");
        db.trust_set("/p", TrustKind::Repo, TrustDecision::Denied)
            .await
            .expect("overwrite");
        assert_eq!(
            db.trust_check("/p/z").await.expect("c"),
            TrustDecision::Denied
        );
        assert_eq!(db.trust_list(None).await.expect("l").items.len(), 1);
        assert!(db.trust_revoke("/p").await.expect("rev"));
        assert!(!db.trust_revoke("/p").await.expect("rev2"));
        assert_eq!(
            db.trust_check("/p/z").await.expect("c"),
            TrustDecision::Unknown
        );
    }

    /// List drains fully by default; an explicit limit truncates and reports it.
    #[tokio::test]
    async fn list_drain_vs_limit_truncation() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for i in 0..4 {
            db.trust_set(&format!("/p{i}"), TrustKind::Dir, TrustDecision::Trusted)
                .await
                .expect("set");
        }
        let all = db.trust_list(None).await.expect("all");
        assert_eq!(all.items.len(), 4);
        assert!(!all.truncated);
        let capped = db.trust_list(Some(2)).await.expect("capped");
        assert_eq!(capped.items.len(), 2);
        assert!(capped.truncated);
    }

    /// The DB `CHECK`s reject out-of-domain raw inserts (defense-in-depth).
    #[tokio::test]
    async fn check_constraints_reject_bad_domain() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(
            db.conn()
                .execute(
                    "INSERT INTO trusted_paths (path, kind, decision, decided_at)
                     VALUES ('/x', 'bogus', 'trusted', 'now')",
                    (),
                )
                .await
                .is_err(),
            "CHECK(kind) must reject unknown kind"
        );
        assert!(
            db.conn()
                .execute(
                    "INSERT INTO trusted_paths (path, kind, decision, decided_at)
                     VALUES ('/x', 'dir', 'maybe', 'now')",
                    (),
                )
                .await
                .is_err(),
            "CHECK(decision) must reject unknown decision"
        );
    }

    /// A3 — asymmetric case rule: a stored `denied` prefix matches
    /// case-INSENSITIVELY (a case-variant of the secret still denies), while a
    /// stored `trusted` prefix matches BYTE-EXACT (a case-variant grants
    /// nothing → `Unknown`).
    #[tokio::test]
    async fn denied_case_insensitive_trusted_byte_exact() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        // /w trusted, /w/secret denied.
        db.trust_set("/w", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("s1");
        db.trust_set("/w/secret", TrustKind::Dir, TrustDecision::Denied)
            .await
            .expect("s2");
        // Case-variant of the DENIED prefix still denies (deepest match, CI).
        // On a case-INSENSITIVE FS (macOS/APFS, Windows) /w/SECRET IS /w/secret,
        // so this is the correct, safe answer. Accepted trade: on a
        // case-SENSITIVE FS (Linux) /w/SECRET is a genuinely different dir and
        // this is an over-deny (false-deny) — deliberately preferred over any
        // risk of a false-trust; callers canonicalize first (A4/T2).
        assert_eq!(
            db.trust_check("/w/SECRET/x").await.expect("c"),
            TrustDecision::Denied
        );
        // Exact-case denied still denies.
        assert_eq!(
            db.trust_check("/w/secret/x").await.expect("c"),
            TrustDecision::Denied
        );

        // TRUSTED never case-folds: a case-variant of a trusted-only prefix
        // grants nothing.
        let db2 = SettingsDb::open_in_memory().await.expect("open");
        db2.trust_set("/FOO", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("s");
        assert_eq!(
            db2.trust_check("/foo/x").await.expect("c"),
            TrustDecision::Unknown
        );
        // Exact case still trusts.
        assert_eq!(
            db2.trust_check("/FOO/x").await.expect("c"),
            TrustDecision::Trusted
        );
    }

    /// A3 tie: an equal-depth CI `denied` beats an exact `trusted`
    /// (false-deny safe).
    #[tokio::test]
    async fn equal_depth_denied_beats_trusted() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/w/secret", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("s1");
        db.trust_set("/w/SECRET", TrustKind::Dir, TrustDecision::Denied)
            .await
            .expect("s2");
        // Query exactly matches trusted /w/secret (depth 2) AND CI-matches
        // denied /w/SECRET (depth 2) → tie → denied wins.
        assert_eq!(
            db.trust_check("/w/secret/x").await.expect("c"),
            TrustDecision::Denied
        );
    }

    /// A6 — filesystem root is too broad to trust OR deny; both entry points
    /// reject it symmetrically, including paths that normalize to root.
    #[tokio::test]
    async fn root_path_rejected_both_decisions() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(matches!(
            db.trust_set("/", TrustKind::Dir, TrustDecision::Trusted)
                .await,
            Err(SettingsError::TrustPathTooBroad { .. })
        ));
        assert!(matches!(
            db.trust_set("/", TrustKind::Dir, TrustDecision::Denied)
                .await,
            Err(SettingsError::TrustPathTooBroad { .. })
        ));
        // Normalizes-to-root variants.
        assert!(matches!(
            db.trust_set("/..", TrustKind::Dir, TrustDecision::Trusted)
                .await,
            Err(SettingsError::TrustPathTooBroad { .. })
        ));
        assert!(matches!(
            db.trust_set("/a/..", TrustKind::Dir, TrustDecision::Denied)
                .await,
            Err(SettingsError::TrustPathTooBroad { .. })
        ));
        // trust_check also rejects root.
        assert!(matches!(
            db.trust_check("/").await,
            Err(SettingsError::TrustPathTooBroad { .. })
        ));
        assert!(matches!(
            db.trust_check("/a/../..").await,
            Err(SettingsError::TrustPathTooBroad { .. })
        ));
    }

    /// A4 — symlink behavior is LEXICAL: this crate never resolves symlinks, so
    /// a symlink path lying inside a trusted dir resolves `Trusted` purely by
    /// string prefix even though its real target may be outside the tree. This
    /// locks the documented enforcement-point contract: a caller gating actual
    /// filesystem access MUST `fs::canonicalize` an existing path BEFORE
    /// `trust_check` (T2 owns that). We assert the lexical answer here;
    /// resolving the escape is NOT this layer's job.
    #[tokio::test]
    async fn symlink_inside_trusted_is_lexically_trusted() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/home/u/proj", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("set");
        // `/home/u/proj/link` might be a symlink whose real target is
        // `/etc/shadow`; lexically it is inside the trusted subtree, so this
        // crate answers Trusted. An un-canonicalizing caller would wrongly grant
        // access to the escape — hence the mandatory pre-canonicalize contract.
        assert_eq!(
            db.trust_check("/home/u/proj/link").await.expect("c"),
            TrustDecision::Trusted
        );
    }

    /// F1 — an NFD query cannot escape an NFC-stored denied prefix: a denied prefix stored in
    /// composed (NFC) form STILL denies a query written in decomposed (NFD)
    /// form. `café` = `caf` + `é`; NFC `é` = U+00E9, NFD `é` = `e` + U+0301.
    /// Pre-fix (`to_lowercase`, no NFC) the two byte-differed and the query
    /// escaped to `Unknown`.
    #[tokio::test]
    async fn nfd_query_escapes_nfc_denied_now_denied() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/w/caf\u{00e9}", TrustKind::Dir, TrustDecision::Denied)
            .await
            .expect("set nfc-denied");
        // Query component in NFD: e + combining acute.
        assert_eq!(
            db.trust_check("/w/cafe\u{0301}/secret").await.expect("c"),
            TrustDecision::Denied
        );
        // Exact NFC form still denies.
        assert_eq!(
            db.trust_check("/w/caf\u{00e9}/secret").await.expect("c"),
            TrustDecision::Denied
        );
    }

    /// F2 — Greek final sigma folds the same on both sides. Denied `ΟΔΟΣ` (uppercase,
    /// medial Σ U+03A3); query `οδος` ends in final sigma `ς` (U+03C2). Under the
    /// old `to_lowercase` the stored side became medial `σ` (U+03C3) while the
    /// query kept `ς`, so it escaped to `Unknown`. Full case-fold maps BOTH
    /// `Σ` and `ς` to `σ`, so the variant STILL denies.
    #[tokio::test]
    async fn final_sigma_variant_denied_now_denied() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set(
            "/s/\u{039f}\u{0394}\u{039f}\u{03a3}",
            TrustKind::Dir,
            TrustDecision::Denied,
        )
        .await
        .expect("set");
        // Lowercase query with FINAL sigma ς at word end.
        assert_eq!(
            db.trust_check("/s/\u{03bf}\u{03b4}\u{03bf}\u{03c2}/x")
                .await
                .expect("c"),
            TrustDecision::Denied
        );
    }

    /// Unicode 17 added the U+A7CE → U+A7CF fold. It extends denials, not grants.
    #[tokio::test]
    async fn new_case_pair_matches_only_a_denied_prefix() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        for (decision, variant) in [
            (TrustDecision::Denied, TrustDecision::Denied),
            (TrustDecision::Trusted, TrustDecision::Unknown),
        ] {
            db.trust_set("/w/\u{a7ce}", TrustKind::Dir, decision)
                .await
                .expect("set");
            assert_eq!(
                db.trust_check("/w/\u{a7ce}/x").await.expect("exact"),
                decision
            );
            assert_eq!(
                db.trust_check("/w/\u{a7cf}/x").await.expect("variant"),
                variant
            );
        }
    }

    /// Documented behavior — Kelvin sign `K` (U+212A) folds to ASCII `k`,
    /// so a denied `kelvin` also denies a `Kelvin`-sign spelling.
    #[tokio::test]
    async fn kelvin_sign_folds_to_k_denied() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/k/kelvin", TrustKind::Dir, TrustDecision::Denied)
            .await
            .expect("set");
        assert_eq!(
            db.trust_check("/k/\u{212a}elvin/x").await.expect("c"),
            TrustDecision::Denied
        );
    }

    /// Documented behavior — `İ` (U+0130) folds to `i` + combining dot
    /// (U+0307) under FULL folding, NOT plain ASCII `i`, so `İ`↔`i` is NOT
    /// folded: a denied `/i/i` does NOT cover a `/i/İ` query → `Unknown`. These
    /// are different dir names on APFS/NTFS, so no same-dir authority hole.
    #[tokio::test]
    async fn dotted_capital_i_not_folded_to_ascii_i() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/i/i", TrustKind::Dir, TrustDecision::Denied)
            .await
            .expect("set");
        // Plain-ascii query still denies (sanity).
        assert_eq!(
            db.trust_check("/i/i/x").await.expect("c"),
            TrustDecision::Denied
        );
        // İ does NOT fold to plain i → no ancestor → Unknown.
        assert_eq!(
            db.trust_check("/i/\u{0130}/x").await.expect("c"),
            TrustDecision::Unknown
        );
    }

    /// Residual trade — `focaccia` 2.0.0 exposes ONLY full folding, whose
    /// `ß`→`ss` mapping DOES fold on the denied side: a denied `/b/ss` also
    /// denies a `/b/ß` query. This over-denies (false-deny = safe); on
    /// mainstream filesystems `ß` and `ss` name DIFFERENT dirs so there is no
    /// same-dir authority hole.
    #[tokio::test]
    async fn eszett_folds_to_ss_denied_documented() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/b/ss", TrustKind::Dir, TrustDecision::Denied)
            .await
            .expect("set");
        assert_eq!(
            db.trust_check("/b/\u{00df}/x").await.expect("c"),
            TrustDecision::Denied
        );
    }

    /// NFC applies to the TRUSTED side too, but stays BYTE-EXACT after
    /// normalization: an NFD-decomposed query matches an NFC-stored trusted
    /// prefix (closes the escape), while a case variant grants NOTHING.
    #[tokio::test]
    async fn trusted_nfc_exact_nfd_query_matches_case_variant_does_not() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/t/caf\u{00e9}", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("set");
        // NFD query for the same name → Trusted (byte-exact post-NFC).
        assert_eq!(
            db.trust_check("/t/cafe\u{0301}/x").await.expect("c"),
            TrustDecision::Trusted
        );
        // Case variant of a trusted-only prefix grants nothing.
        assert_eq!(
            db.trust_check("/t/CAF\u{00c9}/x").await.expect("c"),
            TrustDecision::Unknown
        );
    }

    /// D4c — a fresh trusted root is UNBOUND; `trust_bind` pins an artifact and
    /// `trust_binding` then surfaces the matched root + bound artifact for any
    /// descendant query. Branch is out of the key: only the `artifact_id` is
    /// stored/compared.
    #[tokio::test]
    async fn trust_binding_records_and_reports_artifact() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/repos/A", TrustKind::Repo, TrustDecision::Trusted)
            .await
            .expect("set");

        // Unbound: trusted, no artifact yet.
        assert_eq!(
            db.trust_binding("/repos/A/src/lib.rs").await.expect("bind"),
            TrustBinding::Trusted {
                root: Utf8PathBuf::from("/repos/A"),
                bound_artifact: None,
            }
        );

        // Bind, then the same descendant reports the bound artifact.
        assert!(
            db.trust_bind("/repos/A", "github.com/me/A")
                .await
                .expect("bind"),
            "an existing trusted root binds"
        );
        assert_eq!(
            db.trust_binding("/repos/A/src/lib.rs").await.expect("bind"),
            TrustBinding::Trusted {
                root: Utf8PathBuf::from("/repos/A"),
                bound_artifact: Some("github.com/me/A".into()),
            }
        );
    }

    /// D4c — `trust_bind` refuses a non-trusted target: an absent path and a
    /// `denied` row both return `false` (no row updated), never binding a deny.
    #[tokio::test]
    async fn trust_bind_only_binds_trusted_rows() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert!(
            !db.trust_bind("/repos/absent", "x").await.expect("bind"),
            "no row => false"
        );
        db.trust_set("/repos/D", TrustKind::Dir, TrustDecision::Denied)
            .await
            .expect("set");
        assert!(
            !db.trust_bind("/repos/D", "x").await.expect("bind"),
            "a denied row is never bound"
        );
        assert_eq!(
            db.trust_binding("/repos/D/f").await.expect("bind"),
            TrustBinding::Denied
        );
    }

    /// F2 — race-safe first-write-wins under the refcount model: two
    /// DIFFERENT artifacts CONCURRENTLY reserve their first write under ONE
    /// trusted root; the per-statement-atomic CAS acquire lets EXACTLY ONE bind
    /// (`first: true`), the rival is a fail-loud [`SettingsError::TrustReserveLost`]
    /// naming the winner (`bound: Some(winner)`), and the persisted binding is
    /// the winner's. A later first-writer for a THIRD artifact also loses.
    #[tokio::test]
    async fn trust_acquire_first_write_is_exactly_once_under_a_race() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/repos/one", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("set");

        let (a, b) = (db.clone(), db.clone());
        let (res_a, res_b) = tokio::join!(
            async move { a.trust_acquire_first_write("/repos/one", "art-A").await },
            async move { b.trust_acquire_first_write("/repos/one", "art-B").await },
        );
        // Exactly one Ok(first:true); the other is TrustReserveLost{Some(winner)}.
        let (winner, loser_err) = match (&res_a, &res_b) {
            (Ok(Acquired { first: true }), Err(e)) => ("art-A", e),
            (Err(e), Ok(Acquired { first: true })) => ("art-B", e),
            other => panic!("expected exactly one winner, got {other:?}"),
        };
        match loser_err {
            SettingsError::TrustReserveLost { bound, .. } => {
                assert_eq!(bound.as_deref(), Some(winner), "loss names the winner");
            }
            other => panic!("expected TrustReserveLost, got {other:?}"),
        }

        // The persisted binding is the winner's.
        match db.trust_binding("/repos/one/f").await.expect("binding") {
            TrustBinding::Trusted {
                bound_artifact: Some(bound),
                ..
            } => assert_eq!(bound, winner, "binding is the CAS winner"),
            other => panic!("expected bound-to-winner, got {other:?}"),
        }

        // A late first-writer for a THIRD artifact loses (root already bound).
        let err = db
            .trust_acquire_first_write("/repos/one", "art-C")
            .await
            .expect_err("already-bound root rejects a rival acquire");
        assert!(matches!(err, SettingsError::TrustReserveLost { .. }));
    }

    /// F2 sol-COUNTEREXAMPLE lock: A holds a reserve and B (the SAME artifact,
    /// a concurrent leg) also acquires — B bumps `reserve_refs` rather than
    /// proceeding pin-less. A then FAILS pre-write and releases; because B still
    /// holds a ref, the binding SURVIVES for B (the exact case that unbound the
    /// root out from under B under the old single-CAS model). B then settles
    /// durably → the pin is permanent.
    #[tokio::test]
    async fn concurrent_same_artifact_release_keeps_binding_for_coholder() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/repos/x", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("set");

        // A acquires first (binds, refs=1), B acquires same artifact (refs=2).
        assert_eq!(
            db.trust_acquire_first_write("/repos/x", "art-A")
                .await
                .expect("A acquire"),
            Acquired { first: true }
        );
        assert_eq!(
            db.trust_acquire_first_write("/repos/x", "art-A")
                .await
                .expect("B acquire"),
            Acquired { first: false },
            "same-artifact co-holder bumps the ref, never binds afresh"
        );

        // A fails pre-write → release. Binding SURVIVES (B still holds a ref).
        db.trust_release_write("/repos/x", "art-A")
            .await
            .expect("A release");
        assert!(
            matches!(
                db.trust_binding("/repos/x/f").await.expect("binding"),
                TrustBinding::Trusted { bound_artifact: Some(ref a), .. } if a == "art-A"
            ),
            "co-holder's ref keeps the binding alive after A's release"
        );

        // B settles durably → refs back to 0, pin now PERMANENT.
        db.trust_settle_durable("/repos/x", "art-A")
            .await
            .expect("B settle");
        assert!(matches!(
            db.trust_binding("/repos/x/f").await.expect("binding"),
            TrustBinding::Trusted { bound_artifact: Some(ref a), .. } if a == "art-A"
        ));
        // A durable pin survives even a further (spurious) release-to-zero:
        // bound_durable suppresses the unbind.
        db.trust_acquire_first_write("/repos/x", "art-A")
            .await
            .expect("re-acquire on durable root");
        db.trust_release_write("/repos/x", "art-A")
            .await
            .expect("release back to 0");
        assert!(
            matches!(
                db.trust_binding("/repos/x/f").await.expect("binding"),
                TrustBinding::Trusted {
                    bound_artifact: Some(_),
                    ..
                }
            ),
            "durable pin is not unbound by a later refcount-hits-0 release"
        );
    }

    /// F2 double-release / double-settle catch: releasing (or settling) a
    /// reservation the caller does NOT hold is a fail-loud
    /// [`SettingsError::TrustReleaseNotHeld`], never a silent refcount underflow.
    #[tokio::test]
    async fn release_of_non_held_reservation_is_typed_error() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/repos/y", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("set");
        // Never acquired → release is not-held.
        assert!(matches!(
            db.trust_release_write("/repos/y", "art-A").await,
            Err(SettingsError::TrustReleaseNotHeld { .. })
        ));
        // Acquire, release once (ok), release again = double-release error.
        db.trust_acquire_first_write("/repos/y", "art-A")
            .await
            .expect("acquire");
        db.trust_release_write("/repos/y", "art-A")
            .await
            .expect("first release ok");
        assert!(matches!(
            db.trust_release_write("/repos/y", "art-A").await,
            Err(SettingsError::TrustReleaseNotHeld { .. })
        ));
        // Settling a non-held root is likewise typed.
        assert!(matches!(
            db.trust_settle_durable("/repos/y", "art-A").await,
            Err(SettingsError::TrustReleaseNotHeld { .. })
        ));
    }

    /// F2 refcount monotonicity: SERIAL balanced acquire/release pairs on ONE
    /// root (real in-process SettingsDb) never underflow (`reserve_refs >= 0`
    /// CHECK would trip) and leave the root unbound at refs 0 (no durable
    /// settle). Serial coverage of the net-zero invariant; the CAS↔release
    /// interleaving window is exercised by
    /// [`concurrent_same_artifact_acquire_never_spuriously_loses`].
    #[tokio::test]
    async fn refcount_monotonic_serial() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/repos/z", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("set");
        for _ in 0..64 {
            db.trust_acquire_first_write("/repos/z", "art-A")
                .await
                .expect("acquire");
            db.trust_release_write("/repos/z", "art-A")
                .await
                .expect("release");
        }
        assert_eq!(
            db.trust_binding("/repos/z/f").await.expect("binding"),
            TrustBinding::Trusted {
                root: Utf8PathBuf::from("/repos/z"),
                bound_artifact: None,
            },
            "balanced acquire/release leaves the root unbound (refs 0, not durable)"
        );
    }

    /// F2 sol-MAJOR lock (the ASSIGNED finding): concurrent same-artifact legs
    /// hammering acquire/release on ONE always-trusted root must NEVER return a
    /// SPURIOUS [`SettingsError::TrustReserveLost`] on a genuinely trusted path.
    /// Pre-fix the non-atomic CAS→bump→classify yielded ~0.45% phantom losses
    /// (both `bound: None` and the self-rival `bound: Some(art-A)`) when a
    /// concurrent same-artifact RELEASE nulled the binding mid-acquire; the
    /// bounded retry closes that window — an acquire that lost to a transient
    /// unbind retries and still binds/bumps. Successful releases DO null the
    /// binding, so the retry path is genuinely exercised.
    ///
    /// Every release must also succeed and the count end at zero: the tasks
    /// share ONE connection, so a count read from the connection after the
    /// statement can be another task's, and a decrement that applied would read
    /// as "holds no reservation".
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_same_artifact_acquire_never_spuriously_loses() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/r", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("set");
        let mut tasks = Vec::new();
        for _ in 0..4 {
            let d = db.clone();
            tasks.push(tokio::spawn(async move {
                for _ in 0..1500 {
                    if let Err(e) = d.trust_acquire_first_write("/r", "art-A").await {
                        panic!("spurious acquire loss on a trusted root: {e:?}");
                    }
                    if let Err(e) = d.trust_release_write("/r", "art-A").await {
                        panic!("a held reservation's release failed: {e:?}");
                    }
                }
            }));
        }
        for t in tasks {
            t.await.expect("join");
        }
        // The root stayed TRUSTED throughout (never spuriously denied/unknown).
        assert!(matches!(
            db.trust_binding("/r/f").await.expect("binding"),
            TrustBinding::Trusted { .. }
        ));
        let refs: Vec<i64> = db
            .trust_list(None)
            .await
            .expect("list")
            .items
            .iter()
            .map(|t| t.reserve_refs)
            .collect();
        assert_eq!(refs, [0], "balanced acquires and releases left refs behind");
    }

    /// The durable settle a landed edit makes, against other legs' statements
    /// on the same connection: every settle of a held reservation succeeds.
    #[tokio::test(flavor = "multi_thread", worker_threads = 4)]
    async fn concurrent_settles_of_held_reservations_all_succeed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/s", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("set");
        let mut tasks = Vec::new();
        for _ in 0..4 {
            let d = db.clone();
            tasks.push(tokio::spawn(async move {
                for _ in 0..1500 {
                    d.trust_acquire_first_write("/s", "art-A")
                        .await
                        .expect("acquire a trusted root");
                    if let Err(e) = d.trust_settle_durable("/s", "art-A").await {
                        panic!("a held reservation's settle failed: {e:?}");
                    }
                }
            }));
        }
        for t in tasks {
            t.await.expect("join");
        }
        let refs: Vec<i64> = db
            .trust_list(None)
            .await
            .expect("list")
            .items
            .iter()
            .map(|t| t.reserve_refs)
            .collect();
        assert_eq!(refs, [0], "balanced acquires and settles left refs behind");
    }

    /// F2 crash-recovery (sol r3 finding 1 — NO boot auto-reap): a
    /// `reserve_refs > 0` row surviving a crash is (a) VISIBLE via
    /// [`SettingsDb::trust_list`] AND (b) NOT cleared merely by re-opening — a
    /// re-open must not clobber what could be a LIVE cross-process ref. Only the
    /// EXPLICIT [`SettingsDb::trust_repair_stale_reserves`] clears it: a
    /// NON-durable stale ref unbinds (a rival can then re-TOFU); a `bound_durable`
    /// root keeps its pin (a real prior write) but drops the stale ref. Meanwhile
    /// the stale non-durable pin is conservative-safe — its `reserve_refs > 0`
    /// BLOCKS a rival acquire until the operator repairs.
    #[tokio::test]
    async fn stale_reserve_is_visible_then_cleared_by_explicit_repair() {
        // File-backed so state survives a re-open (the "crash").
        let tmp = std::env::temp_dir().join(format!("hylla-trust-reap-{}.db", std::process::id()));
        let path = Utf8PathBuf::from_path_buf(tmp).expect("utf8 tmp path");
        {
            let db = SettingsDb::open(&path).await.expect("open");
            db.trust_set("/repo", TrustKind::Repo, TrustDecision::Trusted)
                .await
                .expect("set /repo");
            db.trust_set("/dur", TrustKind::Repo, TrustDecision::Trusted)
                .await
                .expect("set /dur");
            // Simulate a crash mid-reserve: a live in-flight ref on each root, one
            // already durable. (Direct writes stand in for a process that died
            // between acquire and settle/release.)
            db.conn()
                .execute(
                    "UPDATE trusted_paths SET artifact_id = 'art-A', reserve_refs = 2
                     WHERE path = '/repo'",
                    (),
                )
                .await
                .expect("stale ref /repo");
            db.conn()
                .execute(
                    "UPDATE trusted_paths SET artifact_id = 'art-A', reserve_refs = 1,
                        bound_durable = 1 WHERE path = '/dur'",
                    (),
                )
                .await
                .expect("stale ref /dur");
        }
        // Re-open does NOT auto-reap: the stale refs SURVIVE (a boot reap would
        // clobber a live cross-process holder). They stay visible + conservative.
        let db = SettingsDb::open(&path).await.expect("reopen");
        let listed = db.trust_list(None).await.expect("list");
        let refs_of = |l: &crate::Listing<TrustedPath>, p: &str| -> i64 {
            l.items
                .iter()
                .find(|t| t.path.as_str() == p)
                .expect("row")
                .reserve_refs
        };
        assert_eq!(refs_of(&listed, "/repo"), 2, "stale ref SURVIVES re-open");
        assert_eq!(
            refs_of(&listed, "/dur"),
            1,
            "durable stale ref survives too"
        );
        // The stale non-durable pin BLOCKS a rival (conservative-safe): the
        // acquire loses the CAS (root still bound to art-A) and fails loud.
        db.trust_acquire_first_write("/repo", "art-B")
            .await
            .expect_err("stale pin blocks a rival until repair");

        // EXPLICIT operator repair clears the stale refs.
        let cleared = db
            .trust_repair_stale_reserves()
            .await
            .expect("explicit repair");
        assert_eq!(cleared, 2, "two stale-ref rows cleared");
        let after = db.trust_list(None).await.expect("list2");
        let row = |p: &str| {
            after
                .items
                .iter()
                .find(|t| t.path.as_str() == p)
                .expect("row")
        };
        let repo = row("/repo");
        assert_eq!(repo.reserve_refs, 0, "stale ref repaired");
        assert_eq!(
            repo.artifact_id, None,
            "never-durable stale pin unbound → a rival can re-TOFU"
        );
        let dur = row("/dur");
        assert_eq!(dur.reserve_refs, 0, "durable root's stale ref also cleared");
        assert_eq!(
            dur.artifact_id.as_deref(),
            Some("art-A"),
            "durable pin survives the repair"
        );
        // A rival can now acquire the repaired non-durable root (no lockout).
        db.trust_acquire_first_write("/repo", "art-B")
            .await
            .expect("rival re-TOFU after repair");
        std::fs::remove_file(path.as_std_path()).ok();
    }

    /// F3/F2 — the EXPLICIT manual `trust_bind` MAY overwrite an existing binding
    /// (unbind = re-run it) AND marks it DURABLE, whereas
    /// `trust_acquire_first_write` never overwrites a rival. Locks the
    /// asymmetry: manual = operator override, TOFU = first-write-only.
    #[tokio::test]
    async fn manual_trust_bind_overwrites_but_acquire_does_not() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/repos/two", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("set");
        assert_eq!(
            db.trust_acquire_first_write("/repos/two", "art-A")
                .await
                .expect("tofu"),
            Acquired { first: true }
        );
        // A rival acquire on the A-bound root loses (no overwrite).
        assert!(matches!(
            db.trust_acquire_first_write("/repos/two", "art-B").await,
            Err(SettingsError::TrustReserveLost { .. })
        ));
        // Manual re-bind OVERWRITES to B (operator override).
        assert!(db.trust_bind("/repos/two", "art-B").await.expect("manual"));
        match db.trust_binding("/repos/two/f").await.expect("binding") {
            TrustBinding::Trusted {
                bound_artifact: Some(bound),
                ..
            } => assert_eq!(bound, "art-B", "manual bind overwrote to B"),
            other => panic!("expected bound-to-B, got {other:?}"),
        }
    }

    /// D4c — `trust_set` upsert (re-affirming a decision) does NOT clobber an
    /// existing binding to `None`: the artifact stays pinned across a re-trust.
    #[tokio::test]
    async fn trust_set_upsert_preserves_binding() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/repos/A", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("set");
        db.trust_bind("/repos/A", "art").await.expect("bind");
        // Re-affirm the trust decision (kind changes); binding must survive.
        db.trust_set("/repos/A", TrustKind::Repo, TrustDecision::Trusted)
            .await
            .expect("re-set");
        assert_eq!(
            db.trust_binding("/repos/A/x").await.expect("bind"),
            TrustBinding::Trusted {
                root: Utf8PathBuf::from("/repos/A"),
                bound_artifact: Some("art".into()),
            }
        );
    }

    /// D4c — an unbound query with no ancestor is `Unknown` (parity with
    /// `trust_check`).
    #[tokio::test]
    async fn trust_binding_no_ancestor_is_unknown() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(
            db.trust_binding("/nowhere/x").await.expect("bind"),
            TrustBinding::Unknown
        );
    }
}
