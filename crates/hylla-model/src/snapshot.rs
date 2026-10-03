//! Real time-travel snapshots: a monotonic [`Snapshot`] number and the
//! [`SnapshotWindow`] that models the `(version_start, version_end)` lineage
//! spine.
//!
//! The Go MVP carried a `version_end`/open-end column on every row and
//! filtered every query by it, but no write path ever closed a window —
//! history rows never physically existed (`docs/archive/RUST_REWRITE_EVALUATION.md`
//! "versioning honesty"). The locked ruling for this rebuild is REAL
//! time-travel: window-closing happens inside the atomic `apply()` (owned by
//! `hylla-storage-sqlite`), and `as_of` (`SnapshotPredicate::At`) reads must
//! see closed rows.
//! This module supplies the pure, storage-independent shape + the
//! forward-only comparator the storage adapter and layer share.
//!
//! # Scaled encoding (three-tier temporal model, SPEC §3.1.2.x / §6.7.6.x)
//! One `i64` encodes both a COMMITTED band and a WORKING sub-sequence via a
//! fixed [`Snapshot::SCALE`] (`1_000_000`): a committed snapshot `N` encodes as
//! `N * SCALE` (working sub-sequence `0`); a working snapshot `(N, seq)` with
//! `seq ∈ 1..SCALE` encodes as `N * SCALE + seq`, so every in-progress GDD edit
//! sorts strictly after committed band `N` and strictly before band `N+1`
//! without minting a new committed integer per keystroke (the bug that caused
//! the Go G3/G5 tar pit). [`Snapshot::promote`] collapses a working snapshot to
//! committed band `N+1` at commit time. DB column names stay `version_start`/
//! `version_end` (byte-identical schema) — the encoding lives in the value, not
//! the column name. Constructors are ADDITIVE: [`Snapshot::new`] stays a raw
//! passthrough so existing unscaled call sites keep their semantics until
//! scaling is adopted per-subsystem in later units.

use serde::{Deserialize, Serialize};

use crate::ModelError;

/// A monotonic, caller-supplied snapshot number (the ingest/edit clock).
///
/// Forward-only per `(artifact_id, branch)`: re-ingesting an earlier commit
/// for the same key must be rejected at the ingest entry point (SPEC
/// §3.1.13/§3.7). This type only carries the comparator + the scaled encoding;
/// the storage layer enforces rejection against persisted state.
///
/// Wire format = bare `i64` newtype (serde-transparent) — the rename from the
/// old snapshot type MUST NOT change persisted/serialized bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct Snapshot(pub i64);

impl Snapshot {
    /// Scale factor separating the COMMITTED band from the WORKING
    /// sub-sequence in the packed `i64` (F1 ruling). A committed band `N`
    /// reserves `[N*SCALE, N*SCALE+SCALE)`; working seqs occupy `1..SCALE`
    /// within it, so `SCALE - 1` uncommitted edits fit before the next band.
    pub const SCALE: i64 = 1_000_000;

    /// Wraps a raw snapshot number verbatim — NO scaling. The additive
    /// escape hatch existing (pre-scaling) call sites/tests use; new code
    /// building the three-tier encoding calls [`Snapshot::committed`] /
    /// [`Snapshot::working`] instead.
    pub fn new(value: i64) -> Self {
        Self(value)
    }

    /// The raw packed `i64` value (band·SCALE + working-seq).
    pub fn value(self) -> i64 {
        self.0
    }

    /// Builds a COMMITTED snapshot for band `n` (encodes `n * SCALE`, working
    /// seq `0`). Fail-loud on negative or overflowing band rather than silently
    /// wrapping the `i64` multiply (release) or panicking (debug) — either would
    /// collapse distant bands onto each other and corrupt ordering. ALL input
    /// arithmetic is `checked_`; no raw `*` on caller values.
    ///
    /// # Errors
    /// [`ModelError::SnapshotBandNegative`] if `n < 0`;
    /// [`ModelError::SnapshotBandOverflow`] if `n * SCALE` overflows `i64`
    /// (i.e. `n > i64::MAX / SCALE`).
    pub fn committed(n: i64) -> Result<Self, ModelError> {
        if n < 0 {
            return Err(ModelError::SnapshotBandNegative { band: n });
        }
        let value = n
            .checked_mul(Self::SCALE)
            .ok_or(ModelError::SnapshotBandOverflow { band: n })?;
        Ok(Self(value))
    }

    /// Builds a WORKING snapshot `(base, seq)` for an in-progress edit
    /// (encodes `base * SCALE + seq`). `seq` MUST fall in `1..SCALE`: `seq < 1`
    /// (incl. NEGATIVE — `working(3,-1)` would encode `2_999_999`, aliasing
    /// `working(2,999_999)`) would alias/underflow the committed band, and
    /// `>= SCALE` would leak into band `base + 1` — all rejected loudly, never
    /// clamped. ALL input arithmetic is `checked_`; no raw `*`/`+` on caller
    /// values (so `base * SCALE + seq` cannot wrap in release nor panic in
    /// debug — e.g. `working(i64::MAX/SCALE, 775_808)` is a typed overflow, not
    /// a wrap).
    ///
    /// # Errors
    /// [`ModelError::WorkingSeqOutOfRange`] if `seq < 1 || seq >= SCALE`;
    /// [`ModelError::SnapshotBandNegative`] if `base < 0`;
    /// [`ModelError::SnapshotBandOverflow`] if `base * SCALE + seq` overflows.
    pub fn working(base: i64, seq: i64) -> Result<Self, ModelError> {
        if !(1..Self::SCALE).contains(&seq) {
            return Err(ModelError::WorkingSeqOutOfRange { seq });
        }
        if base < 0 {
            return Err(ModelError::SnapshotBandNegative { band: base });
        }
        let value = base
            .checked_mul(Self::SCALE)
            .and_then(|scaled| scaled.checked_add(seq))
            .ok_or(ModelError::SnapshotBandOverflow { band: base })?;
        Ok(Self(value))
    }

    /// Promotes a WORKING snapshot `(N, seq)` to COMMITTED band `N + 1` — the
    /// commit-time collapse that turns an accumulated working edit into the
    /// next durable version. Fail-loud if `self` is already committed (nothing
    /// to promote; a double-commit is a caller bug, not a no-op).
    ///
    /// # Errors
    /// [`ModelError::PromoteNotWorking`] if `self` is committed;
    /// [`ModelError::SnapshotBandOverflow`] if `band() + 1` or its scale
    /// multiply overflows `i64` (top-band promote; `band()+1` uses `checked_add`
    /// then [`Snapshot::committed`]'s `checked_mul` — no raw input arithmetic);
    /// [`ModelError::SnapshotBandNegative`] if `band() + 1 < 0`. The last is only
    /// reachable for a RAW LEGACY negative built via [`Snapshot::new`] (scaled
    /// [`Snapshot::committed`]/[`Snapshot::working`] reject negatives at
    /// construction, so their outputs never hit this): `band()` is a TRUNCATING
    /// `i64` divide toward zero, so e.g. `Snapshot::new(-2_500_000)` reports
    /// `is_working()` (`-2_500_000 % SCALE == -500_000 != 0`) with `band() == -2`
    /// (trunc, not floor); `promote` then calls `committed(-1)`, which is the
    /// typed negative-band rejection — never a silent wrap. Raw negatives with
    /// `band() >= -1` (e.g. `-1_500_000` → `band()==-1` → `committed(0)`) promote
    /// to band 0 without error.
    pub fn promote(self) -> Result<Self, ModelError> {
        if !self.is_working() {
            return Err(ModelError::PromoteNotWorking { value: self.0 });
        }
        let next = self
            .band()
            .checked_add(1)
            .ok_or(ModelError::SnapshotBandOverflow { band: self.band() })?;
        Self::committed(next)
    }

    /// The WORKING sub-sequence packed into this snapshot: `value % SCALE`. `0`
    /// for a committed band boundary, `1..SCALE` for a scaled working edit. The
    /// ONE modulo site [`Snapshot::is_committed`]/[`Snapshot::is_working`] derive
    /// from, so committedness has a single definition. Meaningful only for scaled
    /// values; a raw [`Snapshot::new`] legacy value reports per the same modulo
    /// (a truncating remainder — carries the dividend's sign for negatives, see
    /// [`Snapshot::promote`]'s band-truncation caveat).
    pub fn seq(self) -> i64 {
        self.0 % Self::SCALE
    }

    /// True when this snapshot sits on a COMMITTED band boundary (no working
    /// sub-sequence packed in): `seq() == 0`. The committedness predicate the
    /// GDD/reconcile/read paths branch on instead of re-inlining `value % SCALE
    /// == 0`.
    ///
    /// DL-71 caveat: a RAW LEGACY band-0 committed value built via
    /// [`Snapshot::new`] (e.g. `Snapshot::new(7)`, off any SCALE boundary)
    /// reports `is_committed() == false` even though it is committed content —
    /// it carries a non-zero `seq()` by the modulo. Scaled
    /// [`Snapshot::committed`] values are always exact multiples of SCALE, so
    /// this only bites legacy/raw rows (advance.rs treats them via the
    /// first-edit leg regardless; mirrors the module header's scaled-encoding
    /// contract).
    pub fn is_committed(self) -> bool {
        self.seq() == 0
    }

    /// True when a working sub-sequence is packed in — the negation of
    /// [`Snapshot::is_committed`] (`seq() != 0`). Meaningful only for scaled
    /// values; raw [`Snapshot::new`] legacy values report per the same modulo.
    pub fn is_working(self) -> bool {
        !self.is_committed()
    }

    /// The COMMITTED band index of this snapshot (`value / SCALE`), i.e. the
    /// version number ignoring any working sub-sequence.
    pub fn band(self) -> i64 {
        self.0 / Self::SCALE
    }

    /// True when `self` is strictly forward of `prior` — the same
    /// forward-only check the ingest entry point and the storage `apply()`
    /// upsert guard both need, expressed once here so nobody hand-rolls a
    /// `>=`-vs-`>` off-by-one.
    pub fn is_forward_from(self, prior: Snapshot) -> bool {
        self > prior
    }
}

/// A half-open snapshot window `[version_start, version_end)` — the unit of
/// real bi-temporal history. Field names mirror the byte-identical DB columns.
///
/// `version_end = None` means the window is currently open (this is the HEAD
/// state for its key); closing a window records the snapshot at which it
/// stopped being current, so a later `as_of` read can select the row
/// whose window contained the requested snapshot instead of only ever seeing
/// the latest state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotWindow {
    /// The snapshot at which this row became current.
    pub version_start: Snapshot,
    /// The snapshot at which this row stopped being current, or `None` if it
    /// is still open (HEAD).
    pub version_end: Option<Snapshot>,
}

impl SnapshotWindow {
    /// Opens a new window starting at `version_start` with no end (HEAD).
    pub fn open(version_start: Snapshot) -> Self {
        Self {
            version_start,
            version_end: None,
        }
    }

    /// True when this window has no `version_end` yet (it is HEAD).
    pub fn is_open(&self) -> bool {
        self.version_end.is_none()
    }

    /// Closes an open window at `version_end`, enforcing the forward-only
    /// invariant: a window may only close at a snapshot strictly after the
    /// one it started at. Returns a new closed window rather than mutating
    /// in place — window-closing is a state transition, not a field tweak.
    ///
    /// # Errors
    /// Returns [`ModelError::NonForwardVersion`] if `version_end` is not
    /// strictly forward of `version_start`.
    pub fn close(self, version_end: Snapshot) -> Result<Self, ModelError> {
        if !version_end.is_forward_from(self.version_start) {
            return Err(ModelError::NonForwardVersion {
                start: self.version_start.value(),
                end: version_end.value(),
            });
        }
        Ok(Self {
            version_start: self.version_start,
            version_end: Some(version_end),
        })
    }

    /// Validates a window at the WRITE boundary: `version_start` must be
    /// non-negative, and a closed window's `version_end` must be strictly
    /// forward of its start. The pub-field/struct-literal/serde-deserialize
    /// construction paths bypass [`SnapshotWindow::open`]/[`SnapshotWindow::close`]
    /// entirely — this is the single check that rides [`crate::ChangeSet::validate`]
    /// (via [`crate::Node`]/[`crate::Edge`] `Validate`) into the storage
    /// `apply`/`apply_cas` `validate_batch` gate, so a deserialized ChangeSet
    /// carrying `{"version_start":5,"version_end":3}` or a negative start is a
    /// typed reject BEFORE any write, never a silently-persisted invalid window.
    ///
    /// READS deliberately do NOT call this: read-path hydration
    /// (`hylla-storage-sqlite` `reads.rs`) reconstructs windows from persisted
    /// rows and must tolerate legacy raw/band-0 shapes (DL-71) — fail-loud
    /// belongs at the write boundary, read tolerance of history is ratified.
    ///
    /// `end > start >= 0` transitively bans a negative `version_end`, so no
    /// separate below-zero-end arm is needed.
    ///
    /// # Errors
    /// [`ModelError::NegativeSnapshot`] if `version_start < 0` (covers
    /// `i64::MIN`); [`ModelError::NonForwardVersion`] if `version_end` is
    /// `Some` and not strictly forward of `version_start`.
    pub fn validate(&self) -> Result<(), ModelError> {
        if self.version_start.value() < 0 {
            return Err(ModelError::NegativeSnapshot {
                value: self.version_start.value(),
            });
        }
        if let Some(end) = self.version_end
            && !end.is_forward_from(self.version_start)
        {
            return Err(ModelError::NonForwardVersion {
                start: self.version_start.value(),
                end: end.value(),
            });
        }
        Ok(())
    }

    /// Whether `v` falls inside this window: `version_start <= v` and, if
    /// closed, `v < version_end`. This is the predicate an `as_of`
    /// (`crate::SnapshotPredicate::At`) read applies to select the
    /// historically-correct row.
    pub fn contains(&self, v: Snapshot) -> bool {
        v >= self.version_start && self.version_end.is_none_or(|end| v < end)
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    #[test]
    fn snapshot_is_forward_from_smaller() {
        assert!(Snapshot::new(2).is_forward_from(Snapshot::new(1)));
        assert!(!Snapshot::new(1).is_forward_from(Snapshot::new(1)));
        assert!(!Snapshot::new(1).is_forward_from(Snapshot::new(2)));
    }

    #[test]
    fn open_window_has_no_end_and_is_open() {
        let w = SnapshotWindow::open(Snapshot::new(1));
        assert!(w.is_open());
        assert_eq!(w.version_end, None);
    }

    #[test]
    fn close_forward_succeeds_and_stops_being_open() {
        let w = SnapshotWindow::open(Snapshot::new(1))
            .close(Snapshot::new(2))
            .expect("forward close");
        assert!(!w.is_open());
        assert_eq!(w.version_end, Some(Snapshot::new(2)));
    }

    #[test]
    fn close_non_forward_is_rejected() {
        let w = SnapshotWindow::open(Snapshot::new(5));
        let err = w.close(Snapshot::new(5)).unwrap_err();
        assert_eq!(err, ModelError::NonForwardVersion { start: 5, end: 5 });

        let w = SnapshotWindow::open(Snapshot::new(5));
        let err = w.close(Snapshot::new(4)).unwrap_err();
        assert_eq!(err, ModelError::NonForwardVersion { start: 5, end: 4 });
    }

    #[test]
    fn contains_open_window_is_unbounded_above() {
        let w = SnapshotWindow::open(Snapshot::new(3));
        assert!(!w.contains(Snapshot::new(2)));
        assert!(w.contains(Snapshot::new(3)));
        assert!(w.contains(Snapshot::new(100)));
    }

    #[test]
    fn contains_closed_window_excludes_end() {
        let w = SnapshotWindow::open(Snapshot::new(3))
            .close(Snapshot::new(6))
            .unwrap();
        assert!(!w.contains(Snapshot::new(2)));
        assert!(w.contains(Snapshot::new(3)));
        assert!(w.contains(Snapshot::new(5)));
        assert!(!w.contains(Snapshot::new(6)));
    }

    // --- scaled three-tier encoding (F1) -----------------------------------

    #[test]
    fn committed_encodes_band_times_scale() {
        assert_eq!(Snapshot::committed(3).unwrap().value(), 3 * Snapshot::SCALE);
        assert_eq!(Snapshot::committed(0).unwrap().value(), 0);
        assert!(!Snapshot::committed(3).unwrap().is_working());
        assert_eq!(Snapshot::committed(3).unwrap().band(), 3);
    }

    #[test]
    fn committed_band_overflow_is_typed_error() {
        let over = i64::MAX / Snapshot::SCALE + 1;
        assert_eq!(
            Snapshot::committed(over).unwrap_err(),
            ModelError::SnapshotBandOverflow { band: over }
        );
    }

    #[test]
    fn working_encodes_band_times_scale_plus_seq() {
        assert_eq!(
            Snapshot::working(3, 2).unwrap().value(),
            3 * Snapshot::SCALE + 2
        );
        assert!(Snapshot::working(3, 2).unwrap().is_working());
        assert_eq!(Snapshot::working(3, 2).unwrap().band(), 3);
    }

    #[test]
    fn working_seq_zero_or_at_scale_is_typed_error() {
        assert_eq!(
            Snapshot::working(3, 0).unwrap_err(),
            ModelError::WorkingSeqOutOfRange { seq: 0 }
        );
        assert_eq!(
            Snapshot::working(3, Snapshot::SCALE).unwrap_err(),
            ModelError::WorkingSeqOutOfRange {
                seq: Snapshot::SCALE
            }
        );
    }

    #[test]
    fn working_negative_seq_is_typed_error_not_band_underflow() {
        // Falsification F1: working(3,-1) MUST reject, not encode 2_999_999
        // (which aliases working(2,999_999)). Guard is `seq < 1`, not `seq==0`.
        assert_eq!(
            Snapshot::working(3, -1).unwrap_err(),
            ModelError::WorkingSeqOutOfRange { seq: -1 }
        );
        // Prove the alias would have collided had we not rejected.
        assert_eq!(Snapshot::working(2, 999_999).unwrap().value(), 2_999_999);
    }

    #[test]
    fn working_negative_base_is_typed_error() {
        // Falsification F3: base<0 rejected explicitly (checked_mul on a
        // negative doesn't overflow, so an explicit sign guard is required).
        assert_eq!(
            Snapshot::working(-3, 5).unwrap_err(),
            ModelError::SnapshotBandNegative { band: -3 }
        );
    }

    #[test]
    fn committed_negative_band_is_typed_error() {
        // Falsification F3: committed(-7) rejected; snapshot = ingest-count,
        // never negative.
        assert_eq!(
            Snapshot::committed(-7).unwrap_err(),
            ModelError::SnapshotBandNegative { band: -7 }
        );
    }

    #[test]
    fn committed_exact_top_band_boundary() {
        // Falsification F2: base == i64::MAX/SCALE passes (product fits exactly
        // in the band), band+1 overflows. No panic in debug, no wrap in release.
        let top = i64::MAX / Snapshot::SCALE;
        let s = Snapshot::committed(top).expect("exact top band fits");
        assert_eq!(s.value(), top * Snapshot::SCALE);
        assert_eq!(
            Snapshot::committed(top + 1).unwrap_err(),
            ModelError::SnapshotBandOverflow { band: top + 1 }
        );
    }

    #[test]
    fn working_top_band_seq_overflow_boundary_is_checked() {
        // Falsification F2: at base = i64::MAX/SCALE, base*SCALE = i64::MAX -
        // 775_807, so seq 775_807 lands EXACTLY on i64::MAX (Ok) and 775_808
        // overflows the checked_add (typed error, never a debug panic / release
        // wrap). Both seqs are < SCALE so pass the seq-range guard.
        let top = i64::MAX / Snapshot::SCALE;
        let exact = Snapshot::working(top, 775_807).expect("seq lands on i64::MAX");
        assert_eq!(exact.value(), i64::MAX);
        assert_eq!(
            Snapshot::working(top, 775_808).unwrap_err(),
            ModelError::SnapshotBandOverflow { band: top }
        );
    }

    #[test]
    fn promote_at_top_band_overflows_typed_not_panic() {
        // Falsification F2: promoting a working snapshot on the top band must
        // surface a typed overflow via committed()'s checked_mul, never panic.
        let top = i64::MAX / Snapshot::SCALE;
        let w = Snapshot::working(top, 1).expect("top-band working");
        assert_eq!(
            w.promote().unwrap_err(),
            ModelError::SnapshotBandOverflow { band: top + 1 }
        );
    }

    #[test]
    fn promote_working_yields_next_committed_band() {
        for seq in [1, 2, Snapshot::SCALE - 1] {
            let promoted = Snapshot::working(3, seq).unwrap().promote().unwrap();
            assert_eq!(promoted, Snapshot::committed(4).unwrap());
        }
    }

    #[test]
    fn promote_raw_negative_working_hits_typed_negative_band() {
        // NIT lock: promote() # Errors documents SnapshotBandNegative reachable
        // via a RAW legacy negative (Snapshot::new). band() truncates toward
        // zero: -2_500_000/SCALE == -2, is_working() true, promote -> committed(-1).
        let raw = Snapshot::new(-2_500_000);
        assert!(raw.is_working());
        assert_eq!(raw.band(), -2);
        assert_eq!(
            raw.promote().unwrap_err(),
            ModelError::SnapshotBandNegative { band: -1 }
        );
        // band() >= -1 promotes to band 0 without error (trunc-division edge).
        let near_zero = Snapshot::new(-1_500_000);
        assert_eq!(near_zero.band(), -1);
        assert_eq!(
            near_zero.promote().unwrap(),
            Snapshot::committed(0).unwrap()
        );
    }

    #[test]
    fn promote_committed_is_rejected() {
        let committed = Snapshot::committed(3).unwrap();
        assert_eq!(
            committed.promote().unwrap_err(),
            ModelError::PromoteNotWorking {
                value: 3 * Snapshot::SCALE
            }
        );
    }

    #[test]
    fn ordering_working_between_committed_bands() {
        // Working edits on band 3 sort after committed 3, before committed 4.
        let c3 = Snapshot::committed(3).unwrap();
        let c4 = Snapshot::committed(4).unwrap();
        let w = Snapshot::working(3, 500).unwrap();
        assert!(c3 < w && w < c4);
    }

    // --- committedness helper (D2) -----------------------------------------

    #[test]
    fn seq_and_is_committed_agree_on_one_modulo_site() {
        // Committed band boundary: seq 0, is_committed, not working.
        let c = Snapshot::committed(3).unwrap();
        assert_eq!(c.seq(), 0);
        assert!(c.is_committed());
        assert!(!c.is_working());
        // Working edit: seq == packed sub-sequence, not committed, working.
        let w = Snapshot::working(3, 7).unwrap();
        assert_eq!(w.seq(), 7);
        assert!(!w.is_committed());
        assert!(w.is_working());
        // is_working is exactly the negation of is_committed.
        for s in [c, w, Snapshot::new(0), Snapshot::new(7), Snapshot::new(-1)] {
            assert_eq!(s.is_working(), !s.is_committed());
        }
    }

    #[test]
    fn is_committed_raw_legacy_band0_caveat_locked() {
        // DL-71: a RAW legacy band-0 committed value (off any SCALE boundary)
        // reports NOT committed by the modulo — the documented caveat, locked so a
        // refactor cannot silently "fix" it and change advance.rs first-edit routing.
        let raw = Snapshot::new(7);
        assert_eq!(raw.seq(), 7);
        assert!(!raw.is_committed());
        assert!(raw.is_working());
    }

    // --- SnapshotWindow::validate write-path gate (D2) ----------------------

    #[test]
    fn window_validate_accepts_open_and_forward_closed() {
        assert!(SnapshotWindow::open(Snapshot::new(0)).validate().is_ok());
        assert!(SnapshotWindow::open(Snapshot::new(5)).validate().is_ok());
        let closed = SnapshotWindow::open(Snapshot::new(3))
            .close(Snapshot::new(6))
            .unwrap();
        assert!(closed.validate().is_ok());
    }

    #[test]
    fn window_validate_rejects_end_equal_start() {
        // Struct-literal bypasses close()'s guard; validate() must still reject.
        let w = SnapshotWindow {
            version_start: Snapshot::new(5),
            version_end: Some(Snapshot::new(5)),
        };
        assert_eq!(
            w.validate().unwrap_err(),
            ModelError::NonForwardVersion { start: 5, end: 5 }
        );
    }

    #[test]
    fn window_validate_rejects_end_before_start() {
        let w = SnapshotWindow {
            version_start: Snapshot::new(5),
            version_end: Some(Snapshot::new(3)),
        };
        assert_eq!(
            w.validate().unwrap_err(),
            ModelError::NonForwardVersion { start: 5, end: 3 }
        );
    }

    #[test]
    fn window_validate_rejects_negative_start() {
        let w = SnapshotWindow {
            version_start: Snapshot::new(-1),
            version_end: None,
        };
        assert_eq!(
            w.validate().unwrap_err(),
            ModelError::NegativeSnapshot { value: -1 }
        );
    }

    #[test]
    fn window_validate_rejects_i64_min_start() {
        // i64::MIN is the extreme negative — the sign guard, not any arithmetic,
        // catches it (no `-start` that would overflow).
        let w = SnapshotWindow {
            version_start: Snapshot::new(i64::MIN),
            version_end: None,
        };
        assert_eq!(
            w.validate().unwrap_err(),
            ModelError::NegativeSnapshot { value: i64::MIN }
        );
    }

    #[test]
    fn serde_wire_is_bare_i64_newtype_rename_invariant() {
        // The rename MUST NOT change the wire shape: still a transparent bare
        // i64, not a struct/object. Round-trips exactly.
        let s = Snapshot(42);
        let json = serde_json::to_string(&s).expect("serialize");
        assert_eq!(json, "42");
        let back: Snapshot = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(back, s);

        // Window is a struct keyed by the byte-identical DB column names.
        let w = SnapshotWindow {
            version_start: Snapshot(1),
            version_end: Some(Snapshot(3)),
        };
        let wj = serde_json::to_string(&w).expect("serialize window");
        assert_eq!(wj, r#"{"version_start":1,"version_end":3}"#);
    }
}
