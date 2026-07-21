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
//!   access-gate layer owns that step (DL-12). Skipping it lets a symlink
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
//! - Ancestor matching is CASE-ASYMMETRIC and Unicode-aware (DL-14). BOTH sides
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
//! Residual accepted trades (DL-14):
//! - `focaccia` 2.0.0 exposes ONLY FULL Unicode folding (no simple-fold API), so
//!   `ß`↔`ss` DOES fold on the denied side (full mapping `ß`→`ss`): a denied
//!   `.../ss` also denies a `.../ß` sibling. That is an over-deny (false-deny =
//!   safe), and on mainstream filesystems `ß` and `ss` name DIFFERENT
//!   directories so there is no same-dir authority hole either way.
//! - `İ` (U+0130) folds to `i` + combining dot (U+0307) under full folding, NOT
//!   to plain ASCII `i`, so `İ`↔`i` is NOT folded — again different dir names on
//!   APFS/NTFS, no hole. If a future filesystem folds these, re-open DL-14.

use camino::{Utf8Component, Utf8Path, Utf8PathBuf};
use focaccia::CaseFold;
use libsql::{Row, Value};
use time::OffsetDateTime;
use unicode_normalization::UnicodeNormalization;

use crate::util::{self, Listing};
use crate::{SettingsDb, SettingsError};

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
    fn as_str(self) -> &'static str {
        match self {
            TrustKind::Dir => "dir",
            TrustKind::Repo => "repo",
        }
    }

    /// Reconstructs from the stored token; an unknown token = corruption (this
    /// crate + the DB `CHECK` are the sole writers).
    fn from_stored(s: &str) -> Result<Self, SettingsError> {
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
    /// branch is deliberately OUT of the binding key (DL-82).
    pub artifact_id: Option<String>,
    /// When the decision was recorded (UTC).
    pub decided_at: OffsetDateTime,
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
        let canon = normalize_abs_gated(path.as_ref())?;
        let decision_str =
            decision
                .as_stored_str()
                .ok_or_else(|| SettingsError::UnknownTrustDecision {
                    path: canon.to_string(),
                })?;
        let now = util::now_rfc3339()?;
        self.conn()
            .execute(
                "INSERT INTO trusted_paths (path, kind, decision, decided_at)
                 VALUES (?1, ?2, ?3, ?4)
                 ON CONFLICT(path) DO UPDATE SET
                    kind = excluded.kind, decision = excluded.decision,
                    decided_at = excluded.decided_at",
                [
                    Value::Text(canon.to_string()),
                    Value::Text(kind.as_str().to_string()),
                    Value::Text(decision_str.to_string()),
                    Value::Text(now),
                ],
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
        let affected = self
            .conn()
            .execute(
                "DELETE FROM trusted_paths WHERE path = ?1",
                [Value::Text(canon.to_string())],
            )
            .await?;
        Ok(affected > 0)
    }

    /// Lists trust decisions ordered by path (drain / reported-truncation per
    /// SPEC §1.1.22).
    ///
    /// # Errors
    /// Reconstruction or driver failures.
    pub async fn trust_list(
        &self,
        limit: Option<usize>,
    ) -> Result<Listing<TrustedPath>, SettingsError> {
        util::list_drained(
            self.conn(),
            "SELECT path, kind, decision, artifact_id, decided_at FROM trusted_paths ORDER BY path",
            limit,
            row_to_trusted,
        )
        .await
    }

    /// EXPLICIT (manual) bind of `artifact_id` to the TRUSTED root stored at
    /// `path` (D4c target-binding). UNCONDITIONAL UPDATE keyed on the canonical
    /// path AND `decision = 'trusted'`: a `denied` row is never bound, and a
    /// missing/denied path is a `false` return (no row updated), never an error.
    /// Branch is deliberately absent: the binding key is `artifact_id` alone
    /// (DL-82).
    ///
    /// This is the MANUAL surface (an operator/FE re-pointing a root): it MAY
    /// OVERWRITE an existing binding — re-running it is exactly how a root is
    /// re-bound (unbind = re-run `trust_bind`). TOFU does NOT use this: automatic
    /// first-write binding goes through [`SettingsDb::trust_bind_first_write`],
    /// which never overwrites an already-bound root.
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
        let affected = self
            .conn()
            .execute(
                "UPDATE trusted_paths SET artifact_id = ?2
                 WHERE path = ?1 AND decision = 'trusted'",
                [
                    Value::Text(canon.to_string()),
                    Value::Text(artifact_id.to_string()),
                ],
            )
            .await?;
        Ok(affected > 0)
    }

    /// RACE-SAFE first-write-wins TOFU bind (D4c/DL-82, F3): binds `artifact_id`
    /// to the trusted root at `path` ONLY if it is still UNBOUND
    /// (`artifact_id IS NULL`). Conditional single-statement CAS — the
    /// `WHERE ... AND artifact_id IS NULL` clause is the atomic guard, so when two
    /// artifacts race the FIRST successful GDD write under one root, EXACTLY ONE
    /// UPDATE affects a row (`Ok(true)` = this caller won); every other returns
    /// `Ok(false)` (already bound — the loser re-reads and, if the winner pinned a
    /// DIFFERENT artifact, is rejected by the gate). A `denied`/missing path also
    /// returns `false` (no trusted unbound row to CAS). Never overwrites an
    /// existing binding — that is the manual [`SettingsDb::trust_bind`]'s job.
    ///
    /// # Errors
    /// [`SettingsError::RelativeTrustPath`]/[`SettingsError::TrustPathTooBroad`]
    /// on a bad `path`; driver failures otherwise.
    pub async fn trust_bind_first_write(
        &self,
        path: impl AsRef<Utf8Path>,
        artifact_id: &str,
    ) -> Result<bool, SettingsError> {
        let canon = normalize_abs_gated(path.as_ref())?;
        let affected = self
            .conn()
            .execute(
                "UPDATE trusted_paths SET artifact_id = ?2
                 WHERE path = ?1 AND decision = 'trusted' AND artifact_id IS NULL",
                [
                    Value::Text(canon.to_string()),
                    Value::Text(artifact_id.to_string()),
                ],
            )
            .await?;
        Ok(affected > 0)
    }

    /// RELEASES a first-write TOFU reserve after a FAILED GDD leg (S1
    /// reserve-before-write): CLOBBER-SAFE conditional unbind that nulls the
    /// binding ONLY if the trusted row is STILL pinned to `artifact_id`
    /// (`artifact_id = ?2`). The `AND artifact_id = ?2` guard makes it idempotent
    /// and race-safe — a concurrent manual [`SettingsDb::trust_bind`] (or another
    /// artifact's reserve, impossible while we hold the pin) is NEVER overwritten,
    /// so releasing our own aborted reserve cannot strand or clobber a live
    /// binding. A `denied`/missing/differently-bound row returns `false` (nothing
    /// released). Pairs with [`SettingsDb::trust_bind_first_write`]: reserve wins
    /// the CAS pre-write, release undoes it on a failed write; the ONLY residue is
    /// a crash between the two (a transient self-pin, recoverable via explicit
    /// `trust_bind`).
    ///
    /// # Errors
    /// [`SettingsError::RelativeTrustPath`]/[`SettingsError::TrustPathTooBroad`]
    /// on a bad `path`; driver failures otherwise.
    pub async fn trust_release_first_write(
        &self,
        path: impl AsRef<Utf8Path>,
        artifact_id: &str,
    ) -> Result<bool, SettingsError> {
        let canon = normalize_abs_gated(path.as_ref())?;
        let affected = self
            .conn()
            .execute(
                "UPDATE trusted_paths SET artifact_id = NULL
                 WHERE path = ?1 AND decision = 'trusted' AND artifact_id = ?2",
                [
                    Value::Text(canon.to_string()),
                    Value::Text(artifact_id.to_string()),
                ],
            )
            .await?;
        Ok(affected > 0)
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
    /// NFC-normalized (DL-14): `denied` matches under Unicode full case-fold (a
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

/// NFC-normalizes one path component (DL-14). APFS stores names decomposed
/// (NFD); composing to NFC gives both stored-prefix and query a single stable
/// key so a decomposed query cannot escape a composed denied prefix (or vice
/// versa). Cheap: trust sets are tiny and folded per lookup.
fn nfc(seg: &str) -> String {
    seg.nfc().collect()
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

/// Ancestor-or-equal test for DENIED prefixes (A3 + DL-14): NFC-normalize each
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

/// Ancestor-or-equal test for TRUSTED prefixes (A3 + DL-14): NFC-normalize each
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
fn normalize_abs_gated(path: &Utf8Path) -> Result<Utf8PathBuf, SettingsError> {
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
/// `(path, kind, decision, artifact_id, decided_at)` row. `artifact_id`
/// (v5 nullable column) is `None` on any pre-v5 / unbound / denied row.
fn row_to_trusted(row: &Row) -> Result<TrustedPath, SettingsError> {
    let path: String = row.get(0)?;
    let kind: String = row.get(1)?;
    let decision: String = row.get(2)?;
    let artifact_id: Option<String> = row.get(3)?;
    let decided_at: String = row.get(4)?;
    Ok(TrustedPath {
        path: Utf8PathBuf::from(path),
        kind: TrustKind::from_stored(&kind)?,
        decision: TrustDecision::from_stored(&decision)?,
        artifact_id,
        decided_at: util::parse_rfc3339(&decided_at)?,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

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

    /// List drains fully by default; an explicit limit truncates and reports it
    /// (SPEC §1.1.22).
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
    /// `trust_check` (T2 owns that; DL-12). We assert the lexical answer here;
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

    /// DL-14 F1 — the NFD/NFC APFS escape is closed: a denied prefix stored in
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

    /// DL-14 F2 — Greek final sigma no longer diverges. Denied `ΟΔΟΣ` (uppercase,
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

    /// DL-14 documented behavior — Kelvin sign `K` (U+212A) folds to ASCII `k`,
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

    /// DL-14 documented behavior — `İ` (U+0130) folds to `i` + combining dot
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

    /// DL-14 residual trade — `focaccia` 2.0.0 exposes ONLY full folding, whose
    /// `ß`→`ss` mapping DOES fold on the denied side: a denied `/b/ss` also
    /// denies a `/b/ß` query. This over-denies (false-deny = safe); on
    /// mainstream filesystems `ß` and `ss` name DIFFERENT dirs so there is no
    /// same-dir authority hole. (Deviates from the pre-impl DL-14 assumption
    /// that ß↔ss would be un-folded — surfaced for doc ratification.)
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

    /// DL-14 — NFC applies to the TRUSTED side too, but stays BYTE-EXACT after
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

    /// F3(b)/DL-82 — race-safe first-write-wins: two artifacts CONCURRENTLY TOFU
    /// their first write under ONE trusted root; the conditional
    /// `artifact_id IS NULL` CAS lets EXACTLY ONE win (`true`), the other sees the
    /// already-bound row (`false`), and the persisted binding is the winner's —
    /// never a silent overwrite. A later first-writer for a third artifact also
    /// loses (already bound). Both `trust_bind_first_write` calls run on cloned
    /// handles over the same connection, serialized by libsql — the atomic single
    /// statement is what makes the outcome deterministic regardless of order.
    #[tokio::test]
    async fn trust_bind_first_write_is_exactly_once_under_a_race() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/repos/one", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("set");

        let (a, b) = (db.clone(), db.clone());
        let (won_a, won_b) = tokio::join!(
            async move {
                a.trust_bind_first_write("/repos/one", "art-A")
                    .await
                    .expect("A")
            },
            async move {
                b.trust_bind_first_write("/repos/one", "art-B")
                    .await
                    .expect("B")
            },
        );
        assert!(
            won_a ^ won_b,
            "exactly ONE first-writer wins the CAS (got A={won_a} B={won_b})"
        );
        let winner = if won_a { "art-A" } else { "art-B" };

        // The persisted binding is the winner's — the loser never overwrote it.
        match db.trust_binding("/repos/one/f").await.expect("binding") {
            TrustBinding::Trusted {
                bound_artifact: Some(bound),
                ..
            } => assert_eq!(bound, winner, "binding is the CAS winner"),
            other => panic!("expected bound-to-winner, got {other:?}"),
        }

        // A late first-writer for a THIRD artifact loses (root already bound) and
        // still never overwrites.
        assert!(
            !db.trust_bind_first_write("/repos/one", "art-C")
                .await
                .expect("C"),
            "a first-write on an already-bound root is a no-op false"
        );
        match db.trust_binding("/repos/one/f").await.expect("binding") {
            TrustBinding::Trusted {
                bound_artifact: Some(bound),
                ..
            } => assert_eq!(bound, winner, "binding unchanged by the loser"),
            other => panic!("expected bound-to-winner, got {other:?}"),
        }
    }

    /// F3 — the EXPLICIT manual `trust_bind` MAY overwrite an existing binding
    /// (unbind = re-run it), whereas `trust_bind_first_write` never does. Locks
    /// the DL-82 asymmetry: manual = operator override, TOFU = first-write-only.
    #[tokio::test]
    async fn manual_trust_bind_overwrites_but_first_write_does_not() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.trust_set("/repos/two", TrustKind::Dir, TrustDecision::Trusted)
            .await
            .expect("set");
        assert!(
            db.trust_bind_first_write("/repos/two", "art-A")
                .await
                .expect("tofu")
        );
        // TOFU no-op on an already-bound root.
        assert!(
            !db.trust_bind_first_write("/repos/two", "art-B")
                .await
                .expect("tofu2")
        );
        // Manual re-bind OVERWRITES to B.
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
