//! Real time-travel snapshots: a monotonic [`Snapshot`] number and the
//! [`SnapshotWindow`] that models the `(snapshot_start, snapshot_end)` lineage
//! spine.
//!
//! The Go MVP carried a `snapshot_end`/open-end column on every row and
//! filtered every query by it, but no write path ever closed a window —
//! history rows never physically existed. The locked ruling for this rebuild is REAL
//! time-travel: window-closing happens inside the atomic `apply()` (owned by
//! `hylla-storage-sqlite`), and `as_of` (`SnapshotPredicate::At`) reads must
//! see closed rows.
//! This module supplies the pure, storage-independent shape + the
//! forward-only comparator the storage adapter and layer share.
//!
//! # Scaled encoding (three-tier temporal model)
//! One `i64` encodes both a COMMITTED band and a WORKING sub-sequence via a
//! fixed [`Snapshot::SCALE`] (`1_000_000`): a committed snapshot `N` encodes as
//! `N * SCALE` (working sub-sequence `0`); a working snapshot `(N, seq)` with
//! `seq ∈ 1..SCALE` encodes as `N * SCALE + seq`, so every in-progress GDD edit
//! sorts strictly after committed band `N` and strictly before band `N+1`
//! without minting a new committed integer per keystroke (the bug that caused
//! the Go G3/G5 tar pit). [`Snapshot::promote`] collapses a working snapshot to
//! committed band `N+1` at commit time. The DB columns are `snapshot_start`/
//! `snapshot_end`, the same names as the window fields — the encoding lives in
//! the value, not the column name. Constructors are ADDITIVE: [`Snapshot::new`] stays a raw
//! passthrough so existing unscaled call sites keep their semantics until
//! scaling is adopted per-subsystem in later units.

use serde::{Deserialize, Serialize};

use crate::ModelError;

/// A monotonic, caller-supplied snapshot number (the ingest/edit clock).
///
/// Forward-only per `(artifact_id, branch)`: re-ingesting an earlier commit
/// for the same key must be rejected at the ingest entry point. This type
/// only carries the comparator + the scaled encoding; the storage layer
/// enforces rejection against persisted state.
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
    /// The one value [`crate::axes::OPEN`] marks a window's open end, so the
    /// top band's last working slot is `775_806`: `working(i64::MAX/SCALE,
    /// 775_807)` would land on it and is refused. [`Snapshot::committed`] never
    /// lands there, as `OPEN` is no multiple of `SCALE`.
    ///
    /// # Errors
    /// [`ModelError::WorkingSeqOutOfRange`] if `seq < 1 || seq >= SCALE`;
    /// [`ModelError::SnapshotBandNegative`] if `base < 0`;
    /// [`ModelError::SnapshotBandOverflow`] if `base * SCALE + seq` overflows;
    /// [`ModelError::SnapshotReservedForOpen`] if it equals
    /// [`crate::axes::OPEN`].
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
        if value == crate::axes::OPEN {
            return Err(ModelError::SnapshotReservedForOpen { value });
        }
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

    /// The COMMITTED snapshot of the band after this one's: `committed(band() +
    /// 1)`. It is what a writer takes after a head it read, and unlike
    /// [`Snapshot::promote`] it takes a committed head as well as a working one;
    /// a working head's sub-sequence is dropped.
    ///
    /// `band()` is at most `i64::MAX / SCALE` in size, so the `+ 1` cannot
    /// overflow; only the scale multiply inside [`Snapshot::committed`] can.
    ///
    /// # Errors
    /// [`ModelError::SnapshotBandOverflow`] naming the NEXT band if its scale
    /// multiply overflows `i64`; [`ModelError::SnapshotBandNegative`] naming the
    /// next band if it is below zero, which only a raw negative value at or
    /// below `-2 * SCALE` reaches.
    pub fn next_committed(self) -> Result<Self, ModelError> {
        Self::committed(self.band() + 1)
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
    /// Caveat: a RAW LEGACY band-0 committed value built via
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

/// A half-open snapshot window `[snapshot_start, snapshot_end)` — the unit of
/// real bi-temporal history. Field names mirror the DB columns.
///
/// `snapshot_end = None` means the window is currently open (this is the HEAD
/// state for its key); closing a window records the snapshot at which it
/// stopped being current, so a later `as_of` read can select the row
/// whose window contained the requested snapshot instead of only ever seeing
/// the latest state.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct SnapshotWindow {
    /// The snapshot at which this row became current.
    pub snapshot_start: Snapshot,
    /// The snapshot at which this row stopped being current, or `None` if it
    /// is still open (HEAD).
    pub snapshot_end: Option<Snapshot>,
}

impl SnapshotWindow {
    /// Opens a new window starting at `snapshot_start` with no end (HEAD).
    pub fn open(snapshot_start: Snapshot) -> Self {
        Self {
            snapshot_start,
            snapshot_end: None,
        }
    }

    /// True when this window has no `snapshot_end` yet (it is HEAD).
    pub fn is_open(&self) -> bool {
        self.snapshot_end.is_none()
    }

    /// Closes an open window at `snapshot_end`, enforcing the forward-only
    /// invariant: a window may only close at a snapshot strictly after the
    /// one it started at. Returns a new closed window rather than mutating
    /// in place — window-closing is a state transition, not a field tweak.
    ///
    /// # Errors
    /// Returns [`ModelError::NonForwardVersion`] if `snapshot_end` is not
    /// strictly forward of `snapshot_start`.
    pub fn close(self, snapshot_end: Snapshot) -> Result<Self, ModelError> {
        if !snapshot_end.is_forward_from(self.snapshot_start) {
            return Err(ModelError::NonForwardVersion {
                start: self.snapshot_start.value(),
                end: snapshot_end.value(),
            });
        }
        Ok(Self {
            snapshot_start: self.snapshot_start,
            snapshot_end: Some(snapshot_end),
        })
    }

    /// Validates a window at the WRITE boundary: `snapshot_start` must be
    /// non-negative, a closed window's `snapshot_end` must be strictly
    /// forward of its start, and neither bound may be [`crate::axes::OPEN`],
    /// the value that marks an open end. The pub-field/struct-literal/serde-deserialize
    /// construction paths bypass [`SnapshotWindow::open`]/[`SnapshotWindow::close`]
    /// entirely — this is the single check that rides [`crate::ChangeSet::validate`]
    /// (via [`crate::Node`]/[`crate::Edge`] `Validate`) into the storage
    /// `apply`/`apply_cas` `validate_batch` gate, so a deserialized ChangeSet
    /// carrying `{"snapshot_start":5,"snapshot_end":3}` or a negative start is a
    /// typed reject BEFORE any write, never a silently-persisted invalid window.
    ///
    /// READS deliberately do NOT call this: read-path hydration
    /// (`hylla-storage-sqlite` `reads.rs`) reconstructs windows from persisted
    /// rows and must tolerate legacy raw/band-0 shapes — fail-loud
    /// belongs at the write boundary, read tolerance of history is ratified.
    ///
    /// `end > start >= 0` transitively bans a negative `snapshot_end`, so no
    /// separate below-zero-end arm is needed.
    ///
    /// # Errors
    /// [`ModelError::NegativeSnapshot`] if `snapshot_start < 0` (covers
    /// `i64::MIN`); [`ModelError::SnapshotReservedForOpen`] if either bound
    /// is [`crate::axes::OPEN`]; [`ModelError::NonForwardVersion`] if
    /// `snapshot_end` is `Some` and not strictly forward of `snapshot_start`.
    pub fn validate(&self) -> Result<(), ModelError> {
        if self.snapshot_start.value() < 0 {
            return Err(ModelError::NegativeSnapshot {
                value: self.snapshot_start.value(),
            });
        }
        for bound in std::iter::once(self.snapshot_start).chain(self.snapshot_end) {
            if bound.value() == crate::axes::OPEN {
                return Err(ModelError::SnapshotReservedForOpen {
                    value: bound.value(),
                });
            }
        }
        if let Some(end) = self.snapshot_end
            && !end.is_forward_from(self.snapshot_start)
        {
            return Err(ModelError::NonForwardVersion {
                start: self.snapshot_start.value(),
                end: end.value(),
            });
        }
        Ok(())
    }

    /// Whether `v` falls inside this window: `snapshot_start <= v` and, if
    /// closed, `v < snapshot_end`. This is the predicate an `as_of`
    /// (`crate::SnapshotPredicate::At`) read applies to select the
    /// historically-correct row.
    pub fn contains(&self, v: Snapshot) -> bool {
        v >= self.snapshot_start && self.snapshot_end.is_none_or(|end| v < end)
    }

    /// True when this window has a `snapshot_end`: the exact opposite of
    /// [`SnapshotWindow::is_open`]. It reads the end only, so it says nothing
    /// about where the end stands against the start.
    pub fn is_closed(&self) -> bool {
        self.snapshot_end.is_some()
    }

    /// The last snapshot this window was stamped at: its end when it is
    /// closed, its start while it is open.
    ///
    /// It is the end, not the later of the two bounds: a stored window whose
    /// end stands below its start still gives its end.
    pub fn last_stamp(&self) -> Snapshot {
        self.snapshot_end.unwrap_or(self.snapshot_start)
    }

    /// True when this window is open and started exactly at `at`. A closed
    /// window gives `false` whatever its start.
    pub fn opened_at(&self, at: Snapshot) -> bool {
        self.snapshot_start == at && self.snapshot_end.is_none()
    }

    /// True when this window is closed and its end is exactly `at`. It reads
    /// the end only.
    pub fn ends_at(&self, at: Snapshot) -> bool {
        self.snapshot_end == Some(at)
    }

    /// True when this window started at or before `at`: the start half of
    /// [`SnapshotWindow::contains`], with no test of the end.
    pub fn started_by(&self, at: Snapshot) -> bool {
        self.snapshot_start <= at
    }

    /// True when this window started strictly before `at`.
    pub fn started_before(&self, at: Snapshot) -> bool {
        self.snapshot_start < at
    }

    /// The end of this window when it closed at or before `at`, else `None`.
    ///
    /// The end counts at `at` itself, where [`SnapshotWindow::contains`] is
    /// already `false`: a window that ends at `at` is closed by `at` and does
    /// not contain it. It reads the end only, with no test of the start.
    pub fn closed_by(&self, at: Snapshot) -> Option<Snapshot> {
        self.snapshot_end.filter(|end| *end <= at)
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
        assert_eq!(w.snapshot_end, None);
    }

    #[test]
    fn close_forward_succeeds_and_stops_being_open() {
        let w = SnapshotWindow::open(Snapshot::new(1))
            .close(Snapshot::new(2))
            .expect("forward close");
        assert!(!w.is_open());
        assert_eq!(w.snapshot_end, Some(Snapshot::new(2)));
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

    #[test]
    fn next_committed_is_the_band_after_the_head_for_every_kind_of_head() {
        let next = |value: i64| Snapshot::new(value).next_committed();
        let scale = Snapshot::SCALE;

        assert_eq!(next(0), Ok(Snapshot::new(scale)));
        assert_eq!(next(5 * scale), Ok(Snapshot::new(6 * scale)));
        // A working head: its sub-sequence is dropped, the band is not skipped.
        assert_eq!(next(5 * scale + 3), Ok(Snapshot::new(6 * scale)));
        // A raw value below one band.
        assert_eq!(next(7), Ok(Snapshot::new(scale)));

        // Raw negatives: `band()` truncates toward zero.
        assert_eq!(next(-1), Ok(Snapshot::new(scale)));
        assert_eq!(next(-(scale - 1)), Ok(Snapshot::new(scale)));
        assert_eq!(next(-scale), Ok(Snapshot::new(0)));
        assert_eq!(next(-(2 * scale - 1)), Ok(Snapshot::new(0)));
        assert_eq!(
            next(-2 * scale),
            Err(ModelError::SnapshotBandNegative { band: -1 })
        );

        // The top band: the error names the band that could not be built.
        let top = i64::MAX / scale;
        assert_eq!(next((top - 1) * scale), Ok(Snapshot::new(top * scale)));
        assert_eq!(
            next(top * scale),
            Err(ModelError::SnapshotBandOverflow { band: top + 1 })
        );
        assert_eq!(
            next(i64::MAX),
            Err(ModelError::SnapshotBandOverflow { band: top + 1 })
        );

        // One below and one above a band boundary.
        assert_eq!(next(scale - 1), Ok(Snapshot::new(scale)));
        assert_eq!(next(scale), Ok(Snapshot::new(2 * scale)));
        assert_eq!(next(scale + 1), Ok(Snapshot::new(2 * scale)));
        assert_eq!(next(top * scale - 1), Ok(Snapshot::new(top * scale)));

        // The `+ 1` on a band cannot overflow: a division by SCALE leaves the
        // band of either integer extreme far inside `i64`.
        assert_eq!(Snapshot::new(i64::MAX).band(), top);
        assert_eq!(Snapshot::new(i64::MIN).band(), -top);
        assert!(top.checked_add(1).is_some() && (-top).checked_add(1).is_some());
        assert_eq!(
            next(i64::MIN),
            Err(ModelError::SnapshotBandNegative { band: -top + 1 })
        );
    }

    /// A window `[start, end)` built with no validation, so a test can hold
    /// one whose end stands at or below its start, as a stored row may.
    fn raw_window(start: i64, end: Option<i64>) -> SnapshotWindow {
        SnapshotWindow {
            snapshot_start: Snapshot::new(start),
            snapshot_end: end.map(Snapshot::new),
        }
    }

    #[test]
    fn is_closed_is_the_opposite_of_is_open_and_reads_the_end_only() {
        let open = raw_window(3, None);
        let closed = raw_window(3, Some(6));
        let reversed = raw_window(6, Some(3));
        assert!(!open.is_closed());
        assert!(closed.is_closed());
        assert!(reversed.is_closed());
        for window in [open, closed, reversed] {
            assert_eq!(window.is_closed(), !window.is_open());
        }
    }

    #[test]
    fn last_stamp_is_the_end_when_closed_and_the_start_when_open() {
        assert_eq!(raw_window(3, None).last_stamp(), Snapshot::new(3));
        assert_eq!(raw_window(3, Some(6)).last_stamp(), Snapshot::new(6));
        // The end, not the later bound.
        assert_eq!(raw_window(6, Some(3)).last_stamp(), Snapshot::new(3));
    }

    #[test]
    fn opened_at_needs_the_exact_start_and_no_end() {
        let open = raw_window(3, None);
        assert!(open.opened_at(Snapshot::new(3)));
        assert!(!open.opened_at(Snapshot::new(2)));
        assert!(!open.opened_at(Snapshot::new(4)));

        let closed = raw_window(3, Some(6));
        assert!(!closed.opened_at(Snapshot::new(3)));
        assert!(!closed.opened_at(Snapshot::new(6)));
    }

    #[test]
    fn ends_at_needs_the_exact_end() {
        let closed = raw_window(3, Some(6));
        assert!(closed.ends_at(Snapshot::new(6)));
        assert!(!closed.ends_at(Snapshot::new(5)));
        assert!(!closed.ends_at(Snapshot::new(7)));
        assert!(!closed.ends_at(Snapshot::new(3)));

        assert!(!raw_window(3, None).ends_at(Snapshot::new(3)));
        // The end only: the start is not asked.
        assert!(raw_window(6, Some(3)).ends_at(Snapshot::new(3)));
    }

    #[test]
    fn started_by_counts_the_start_itself_and_started_before_does_not() {
        for window in [raw_window(3, None), raw_window(3, Some(6))] {
            assert!(!window.started_by(Snapshot::new(2)));
            assert!(window.started_by(Snapshot::new(3)));
            assert!(window.started_by(Snapshot::new(4)));
            // No test of the end: true at the end and past it.
            assert!(window.started_by(Snapshot::new(6)));
            assert!(window.started_by(Snapshot::new(7)));

            assert!(!window.started_before(Snapshot::new(2)));
            assert!(!window.started_before(Snapshot::new(3)));
            assert!(window.started_before(Snapshot::new(4)));
        }
    }

    #[test]
    fn closed_by_counts_the_end_itself_where_contains_is_already_false() {
        let closed = raw_window(3, Some(6));
        assert_eq!(closed.closed_by(Snapshot::new(2)), None);
        assert_eq!(closed.closed_by(Snapshot::new(3)), None);
        assert_eq!(closed.closed_by(Snapshot::new(5)), None);
        assert_eq!(closed.closed_by(Snapshot::new(6)), Some(Snapshot::new(6)));
        assert_eq!(closed.closed_by(Snapshot::new(7)), Some(Snapshot::new(6)));

        // At the exact end the window is closed by the pin and does not
        // contain it; one pin earlier it contains it and is not closed by it.
        assert!(!closed.contains(Snapshot::new(6)));
        assert!(closed.contains(Snapshot::new(5)));
        // Below the start neither holds, so the two are not opposites.
        assert!(!closed.contains(Snapshot::new(2)));

        assert_eq!(raw_window(3, None).closed_by(Snapshot::new(100)), None);
        // The end only: the start is not asked.
        assert_eq!(
            raw_window(6, Some(3)).closed_by(Snapshot::new(4)),
            Some(Snapshot::new(3))
        );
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
    fn working_top_band_stops_below_the_open_end() {
        // At base = i64::MAX/SCALE, base*SCALE = i64::MAX - 775_807. Seq 775_806
        // is the last real snapshot; 775_807 lands on the open-end marker and is
        // refused; 775_808 overflows the checked_add (a typed error, never a
        // debug panic or release wrap). Each seq is < SCALE, so each passes the
        // seq-range guard.
        let top = i64::MAX / Snapshot::SCALE;
        let last = Snapshot::working(top, 775_806).expect("the last working slot");
        assert_eq!(last.value(), crate::axes::OPEN - 1);
        assert_eq!(
            Snapshot::working(top, 775_807).unwrap_err(),
            ModelError::SnapshotReservedForOpen {
                value: crate::axes::OPEN
            }
        );
        assert_eq!(
            Snapshot::working(top, 775_808).unwrap_err(),
            ModelError::SnapshotBandOverflow { band: top }
        );
    }

    #[test]
    fn committed_never_lands_on_the_open_end() {
        assert_ne!(crate::axes::OPEN % Snapshot::SCALE, 0);
        let top = Snapshot::committed(i64::MAX / Snapshot::SCALE).expect("top band");
        assert!(top.value() < crate::axes::OPEN);
    }

    #[test]
    fn window_validate_refuses_the_open_end_as_a_bound() {
        let open = Snapshot::new(crate::axes::OPEN);
        let cases = [
            (
                "closed at the open end",
                raw_window(5, Some(crate::axes::OPEN)),
            ),
            ("open from the open end", SnapshotWindow::open(open)),
        ];
        for (name, window) in cases {
            assert_eq!(
                window.validate().unwrap_err(),
                ModelError::SnapshotReservedForOpen {
                    value: crate::axes::OPEN
                },
                "{name}"
            );
        }
        assert!(
            raw_window(5, Some(crate::axes::OPEN - 1))
                .validate()
                .is_ok(),
            "one below the open end is a real close"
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
        // A RAW legacy band-0 committed value (off any SCALE boundary)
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
            snapshot_start: Snapshot::new(5),
            snapshot_end: Some(Snapshot::new(5)),
        };
        assert_eq!(
            w.validate().unwrap_err(),
            ModelError::NonForwardVersion { start: 5, end: 5 }
        );
    }

    #[test]
    fn window_validate_rejects_end_before_start() {
        let w = SnapshotWindow {
            snapshot_start: Snapshot::new(5),
            snapshot_end: Some(Snapshot::new(3)),
        };
        assert_eq!(
            w.validate().unwrap_err(),
            ModelError::NonForwardVersion { start: 5, end: 3 }
        );
    }

    #[test]
    fn window_validate_rejects_negative_start() {
        let w = SnapshotWindow {
            snapshot_start: Snapshot::new(-1),
            snapshot_end: None,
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
            snapshot_start: Snapshot::new(i64::MIN),
            snapshot_end: None,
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

        // The window serializes under its field names.
        let w = SnapshotWindow {
            snapshot_start: Snapshot(1),
            snapshot_end: Some(Snapshot(3)),
        };
        let wj = serde_json::to_string(&w).expect("serialize window");
        assert_eq!(wj, r#"{"snapshot_start":1,"snapshot_end":3}"#);
    }

    #[test]
    fn window_wire_uses_the_snapshot_names_and_reads_them_back() {
        let cases = [
            (
                "open",
                raw_window(1, None),
                r#"{"snapshot_start":1,"snapshot_end":null}"#,
            ),
            (
                "closed",
                raw_window(1, Some(3)),
                r#"{"snapshot_start":1,"snapshot_end":3}"#,
            ),
        ];
        for (name, window, wire) in cases {
            assert_eq!(
                serde_json::to_string(&window).expect("serialize"),
                wire,
                "{name}"
            );
            let back: SnapshotWindow = serde_json::from_str(wire).expect("deserialize");
            assert_eq!(back, window, "{name}");
        }
        // The old version names are refused on the wire.
        assert!(
            serde_json::from_str::<SnapshotWindow>(r#"{"version_start":1,"version_end":3}"#)
                .is_err()
        );
    }
}
