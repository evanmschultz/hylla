//! Activation decay — the pure recency/usage curve `hylla-search` applies to
//! the NON-VERSIONED activation side-table (INV-118's third axis).
//!
//! Storage (`hylla-storage-sqlite`'s `activation` table) persists only the raw
//! counters (`usage_count`, `last_used_snapshot`); the SEMANTICS — how a usage
//! signal decays with recency and how strongly repeat-use pulls a node up —
//! are owned HERE, kept a pure function so the rerank blend (Wt4) and property
//! tests exercise it in isolation. Parameters (`half_life`, `floor`) are the
//! GLOBAL weights knobs (OQ7), carried as `hylla_model::weights` DOMAIN TYPES
//! so their domains hold in every profile; this module never reads config
//! itself.
//!
//! The curve, deliberately anti "rich-get-richer":
//!
//! ```text
//! decayed = floor + (1 - floor) · usage_factor · recency
//!   usage_factor = 1 - 0.5^usage_count       ∈ [0, 1]  (0 at count 0, saturates → 1)
//!   recency      = 0.5^(bands / half_life)   ∈ (0, 1]  (1 at distance 0)
//!   bands        = max(0, now - last_used) / Snapshot::SCALE   (SNAPSHOT units)
//! ```
//!
//! **Unit contract (Wt3 falsify MAJOR fix).** `half_life` is
//! `weights.decay_half_life_snapshots` — measured in SNAPSHOTS (ingest/commit
//! bands), NOT raw packed [`Snapshot::value`] units. Production mints scaled
//! [`Snapshot::committed(n)`](hylla_model::Snapshot::committed)` = n·SCALE`, so
//! the raw packed delta between two adjacent snapshots is `SCALE` (`1_000_000`),
//! not `1`. `decayed` therefore converts the raw delta to band units by dividing
//! by the SINGLE-SOURCED [`Snapshot::SCALE`] before applying `half_life` — a
//! one-snapshot gap decays by exactly one `1/half_life` step, never collapsing
//! to `floor`. Working sub-sequences decay as FRACTIONAL bands (float divide),
//! so an in-progress GDD edit is a sliver of a band, not a full one.
//!
//! Two decisions this locks:
//! - **Mandatory floor.** The result is BOUNDED-BY-CONSTRUCTION to `[floor, 1]`
//!   — the above-floor term is a product of non-negative factors, so it can
//!   only ADD to `floor`, never drop below it. A cold / long-unused node keeps
//!   at least `floor` of activation multiplier, so it is never permanently
//!   buried (the exploration side is UCB, added by Wt4). This is a domain floor,
//!   NOT a silent cap of a caller-supplied limit.
//! - **Diminishing repeat-use.** `usage_factor = 1 - 0.5^count` saturates: the
//!   first serve buys +0.5, the tenth almost nothing — a heavily-served node
//!   cannot run away from the pack on usage alone.

use hylla_model::Snapshot;
use hylla_model::weights::{PositiveWeight, UnitWeight};

/// Computes a node's activation multiplier `r ∈ [floor, 1]` from its raw usage
/// counters, decayed by recency (INV-117's `r(activation)` factor).
///
/// Monotone DECREASING in the snapshot distance `now_snapshot - last_used`
/// (older use = weaker signal) and INCREASING in `usage_count` (more use =
/// stronger, with diminishing returns). The above-floor part halves every
/// `half_life` of distance (the half-life property), independent of
/// `usage_count`.
///
/// Units: `last_used_snapshot`/`now_snapshot` are raw packed [`Snapshot`]s (as
/// stored) and `half_life` is in SNAPSHOTS (bands). The conversion is done HERE
/// — the raw packed delta is divided by the single-sourced [`Snapshot::SCALE`]
/// to yield band distance — so callers pass snapshots verbatim and never
/// hand-roll the scale (the Wt3-falsify unit-mismatch class). A `last_used`
/// AHEAD of `now` (should not happen under forward-only ingest) is treated as
/// distance `0` (full recency), never a negative distance that would AMPLIFY
/// the signal above its `distance = 0` value; the raw subtraction is
/// [`i64::checked_sub`] so an adversarially corrupt `last = i64::MIN` clamps to
/// distance `0` rather than overflowing (debug panic / release wrap).
///
/// The output is always finite in `[floor, 1]` (it reaches `1.0` only once
/// `0.5^usage_count` underflows f64 at `distance 0`), and that holds in EVERY
/// build profile because the preconditions are the argument TYPES:
/// [`PositiveWeight`] cannot be `0` (the divisor), [`UnitWeight`] cannot leave
/// `[0, 1]`, and neither can be NaN. **A `debug_assert` cannot carry this**: it
/// is compiled out of the binary a user runs, where `half_life = -1.0` with
/// `floor = 5.0` yields `1.5` and `half_life = 0.0` yields `NaN`, silently.
///
/// Returned `f32`: the blend (Wt4) multiplies rank scores by it; `f32` is ample
/// precision for a rank weight and keeps the hit-vector compact. The `[floor, 1]`
/// bound holds to `f32` precision — the narrowing cast may land within a
/// half-ULP of `floor` (harmless + monotone for a rank multiplier).
pub fn decayed(
    usage_count: u64,
    last_used_snapshot: Snapshot,
    now_snapshot: Snapshot,
    half_life: PositiveWeight,
    floor: UnitWeight,
) -> f32 {
    let (half_life, floor) = (half_life.get(), floor.get());

    // Forward-only + overflow-safe: a last_used ahead of now (or an
    // adversarially corrupt last = i64::MIN whose subtraction would overflow)
    // clamps to raw delta 0 so the signal is never amplified above its freshest
    // value (a domain guard, not a silent truncation of a caller limit).
    let raw_delta = now_snapshot
        .value()
        .checked_sub(last_used_snapshot.value())
        .unwrap_or(0)
        .max(0);
    // Convert raw packed units → SNAPSHOT (band) units via the single-sourced
    // model SCALE, so `half_life` (measured in snapshots) applies per band, not
    // per raw packed unit (Wt3-falsify MAJOR fix). Float divide keeps working
    // sub-sequences as fractional bands.
    let distance = raw_delta as f64 / Snapshot::SCALE as f64;

    // recency ∈ (0, 1]: 1.0 at distance 0, halving every half_life; underflows
    // cleanly to 0.0 for enormous distances (never NaN, half_life > 0).
    let recency = 0.5_f64.powf(distance / half_life);
    // usage_factor ∈ [0, 1): 0 at count 0, saturating toward 1 with diminishing
    // returns (anti rich-get-richer). 0.5^count underflows to 0 for large count.
    let usage_factor = 1.0 - 0.5_f64.powf(usage_count as f64);

    let r = floor + (1.0 - floor) * usage_factor * recency;
    r as f32
}

#[cfg(test)]
mod tests {
    use hylla_model::Snapshot;

    use super::*;

    const HALF_LIFE: f64 = 30.0;
    const FLOOR: f64 = 0.1;

    fn half_life() -> PositiveWeight {
        PositiveWeight::new(HALF_LIFE).unwrap()
    }

    fn floor() -> UnitWeight {
        UnitWeight::new(FLOOR).unwrap()
    }

    /// `last`/`now` are SNAPSHOT (band) indices, minted via the production
    /// [`Snapshot::committed`] scaled encoding — the same values real ingest
    /// records, so the test exercises the raw→band conversion instead of
    /// masking it with unscaled [`Snapshot::new`] literals (Wt3-falsify).
    fn d(count: u64, last: i64, now: i64) -> f32 {
        decayed(
            count,
            Snapshot::committed(last).unwrap(),
            Snapshot::committed(now).unwrap(),
            half_life(),
            floor(),
        )
    }

    /// The curve's preconditions, which a `debug_assert` can only check in a
    /// dev build — in release the same arguments yield `1.5` and `NaN`
    /// silently. No value reaches the curve to produce either, so the REFUSAL
    /// is what there is to test.
    #[test]
    fn a_half_life_or_floor_that_breaks_the_curve_cannot_be_constructed() {
        for bad in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert!(PositiveWeight::new(bad).is_err(), "half_life took {bad}");
        }
        for bad in [5.0, -0.5, f64::NAN, f64::INFINITY] {
            assert!(UnitWeight::new(bad).is_err(), "floor took {bad}");
        }
    }

    #[test]
    fn zero_usage_sits_exactly_on_the_floor() {
        // usage_factor = 0 ⇒ decayed == floor, regardless of recency.
        assert_eq!(d(0, 0, 0), FLOOR as f32);
        assert_eq!(d(0, 0, 100), FLOOR as f32);
    }

    #[test]
    fn never_below_floor_across_a_wide_grid() {
        for count in [0u64, 1, 5, 50, 10_000] {
            for dist in [0i64, 1, 30, 300, 1_000_000] {
                let v = d(count, 0, dist);
                assert!(
                    v >= FLOOR as f32,
                    "decayed({count}, dist={dist}) = {v} dropped below floor {FLOOR}"
                );
                assert!(v <= 1.0, "decayed must stay within [floor, 1.0], got {v}");
            }
        }
    }

    #[test]
    fn monotone_decreasing_in_distance() {
        let mut prev = f32::INFINITY;
        for dist in [0i64, 10, 30, 60, 120, 500] {
            let v = d(4, 0, dist);
            assert!(v <= prev, "recency must not increase with distance");
            prev = v;
        }
    }

    #[test]
    fn monotone_increasing_in_usage() {
        let mut prev = f32::NEG_INFINITY;
        for count in [0u64, 1, 2, 4, 8, 16] {
            let v = d(count, 0, 0);
            assert!(v >= prev, "more usage must not decrease activation");
            prev = v;
        }
    }

    #[test]
    fn half_life_halves_the_above_floor_part() {
        // The above-floor signal must halve every HALF_LIFE of distance,
        // independent of usage_count.
        let base = d(6, 0, 0) as f64 - FLOOR;
        let after_one = d(6, 0, HALF_LIFE as i64) as f64 - FLOOR;
        let after_two = d(6, 0, (2.0 * HALF_LIFE) as i64) as f64 - FLOOR;
        assert!(
            (after_one - base / 2.0).abs() < 1e-6,
            "one half-life must halve the above-floor part: {after_one} vs {}",
            base / 2.0
        );
        assert!(
            (after_two - base / 4.0).abs() < 1e-6,
            "two half-lives must quarter it: {after_two} vs {}",
            base / 4.0
        );
    }

    #[test]
    fn future_last_used_clamps_to_distance_zero_never_amplifies() {
        // last_used ahead of now ⇒ treated as distance 0, identical to the
        // freshest value — never amplified above it.
        assert_eq!(d(3, 100, 50), d(3, 50, 50));
    }

    #[test]
    fn one_snapshot_gap_decays_by_one_band_not_a_scale_of_raw_units() {
        // Wt3-falsify MAJOR regression: production mints scaled
        // Snapshot::committed(n) = n·SCALE. A ONE-snapshot gap must decay by
        // exactly one 1/half_life step (0.5^(1/30)), staying ALIVE — NOT
        // collapse to floor via a raw 1e6-unit distance.
        let v = decayed(
            1,
            Snapshot::committed(1).unwrap(),
            Snapshot::committed(2).unwrap(),
            half_life(),
            floor(),
        ) as f64;
        // usage_factor(1) = 0.5; recency = 0.5^(1/30).
        let expected = FLOOR + (1.0 - FLOOR) * 0.5 * 0.5_f64.powf(1.0 / HALF_LIFE);
        assert!(
            (v - expected).abs() < 1e-6,
            "1-band decay {v} must match {expected}"
        );
        // The old counterexample (raw-unit distance) returned ≈ floor (0.1);
        // with band units it is ≈ 0.54 — provably alive.
        assert!(
            v > 0.5,
            "1-snapshot signal must be alive (~0.54), never collapsed to floor {FLOOR}: {v}"
        );
    }

    #[test]
    fn working_subsequence_is_a_fractional_band_not_a_full_step() {
        // A working sub-sequence (in-progress GDD edit) inside band N decays as
        // a FRACTION of a band, strictly less than a full one-band step.
        let last = Snapshot::committed(5).unwrap();
        let now = Snapshot::working(5, Snapshot::SCALE / 2).unwrap(); // +0.5 band
        let half_band = decayed(4, last, now, half_life(), floor()) as f64;
        let full_band = decayed(
            4,
            Snapshot::committed(5).unwrap(),
            Snapshot::committed(6).unwrap(),
            half_life(),
            floor(),
        ) as f64;
        let zero = decayed(4, last, last, half_life(), floor()) as f64;
        assert!(
            zero > half_band && half_band > full_band,
            "half-band decay {half_band} must sit between distance-0 {zero} and one-band {full_band}"
        );
    }
}
