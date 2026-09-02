//! Regression tripwire: measured size goal for the full `hylla` CLI (DL-111).
//!
//! `cargo xtask size` release-builds `hylla-cli` (default = full features),
//! stats the emitted `hylla` binary, and compares it with [`MAX_CLI_MIB`].
//! Over-goal = loud FAIL with the exact overage + a non-zero exit until explicit
//! review produces a correction or an honest measured rebaseline. The fixed
//! value is not a permanent capability veto. This runs as the final local `ci`
//! step (after test+coverage) so a red tripwire is reported against a known-good
//! build; root hosted CI does not invoke this aggregate command.
//!
//! WHY a size gate at all: HYLLA.md §3 ("Size") makes the small-fast binary a
//! CONSEQUENCE of YAGNI code, not a capability-blocking gate — but a measured
//! goal (adjustable when justified capability needs it) keeps accidental bloat
//! visible. The slim sidecar (≤22 MiB) goal is NOT yet measurable: it depends on the Q4
//! feature matrix (llm/doc/serve/gdd) that does not exist yet, so it is a
//! reported SKIP — never a faked measurement (NO SILENT CAPS / never false
//! PASS).

use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

use crate::run;

/// Bytes per mebibyte — the unit every budget is stated in.
const MIB: u64 = 1024 * 1024;

/// Current full-CLI measured size goal in MiB.
///
/// A bloat TRIPWIRE, never a functionality cap: it exists so accidental growth
/// is visible, and it sits far enough above the measured binary that one
/// dependency bump cannot turn it into a veto on spec'd capability. Honest floor
/// is ~20 MiB — libsql-ffi, rustls, the tree-sitter grammars and pdfium are
/// statically linked by design. Adjustable by honest measured rebaseline when a
/// spec'd capability needs it (HYLLA.md §3).
const MAX_CLI_MIB: u64 = 40;

/// Slim-sidecar measured size goal in MiB, reported as SKIP until the Q4 feature
/// matrix exists to build a slim variant. Named here purely so the SKIP line
/// states the real target instead of a magic number.
const SLIM_SIDECAR_MIB: u64 = 22;

/// The size comparator and its two operand types.
///
/// An inverted size gate reports confidently in the WRONG direction — undersized
/// binaries fail, oversized ones pass — so pairing a value to the right parameter must
/// be a compiler obligation. Distinct types alone do not carry that obligation wherever
/// their tuple constructors are in scope, because re-wrapping each value in the other
/// type is then a legal edit. This module is that scope: outside it the fields are
/// unreachable, so `size` reaches the operands only through the two named constructors,
/// and neither accepts the other's quantity. The tests below sit INSIDE the scope and do
/// use the tuple constructors — that is what lets them feed the comparator boundary
/// values without a real build, and it is why the seal is a module rather than a type.
mod budget {
    use super::MIB;

    /// Size of the artifact actually on disk.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct MeasuredBytes(u64);

    /// Size goal an artifact is judged against.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct BudgetBytes(u64);

    impl MeasuredBytes {
        /// A measurement comes off the emitted artifact's own metadata; outside this
        /// module there is no other way in, so a goal cannot pose as one.
        pub(super) fn of(meta: &std::fs::Metadata) -> Self {
            Self(meta.len())
        }
    }

    impl BudgetBytes {
        /// Goals are stated in MiB; outside this module there is no other way in, so
        /// a byte count cannot pose as one.
        pub(super) fn mib(mib: u64) -> Self {
            Self(mib * MIB)
        }
    }

    /// A binary that is within the current goal: carries the numbers so the caller can
    /// print the exact measurement + headroom.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct WithinBudget {
        pub(super) bytes: u64,
        pub(super) budget_bytes: u64,
    }

    /// A binary that exceeds the current goal: carries the exact overage for a
    /// fail-loud message + non-zero exit.
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct OverBudget {
        pub(super) bytes: u64,
        pub(super) budget_bytes: u64,
        pub(super) overage_bytes: u64,
    }

    /// Pure budget comparator: `Ok(WithinBudget)` when the measurement is at or under
    /// the goal (exactly-at-budget PASSES — the budget is inclusive), else
    /// `Err(OverBudget)` carrying the exact overage. Pure + total so it is unit-tested
    /// in isolation (under / at / over) without a real build. Lives inside the seal
    /// because it is the only reader that needs the raw operands; exposing an accessor
    /// instead would hand every caller the material to re-wrap.
    pub(super) fn check_budget(
        measured: MeasuredBytes,
        budget: BudgetBytes,
    ) -> Result<WithinBudget, OverBudget> {
        let (bytes, budget_bytes) = (measured.0, budget.0);
        if bytes <= budget_bytes {
            Ok(WithinBudget {
                bytes,
                budget_bytes,
            })
        } else {
            OverBudget {
                bytes,
                budget_bytes,
                overage_bytes: bytes - budget_bytes,
            }
            .into_err()
        }
    }

    impl OverBudget {
        /// Wrap self in `Err` — keeps [`check_budget`] terse.
        fn into_err(self) -> Result<WithinBudget, OverBudget> {
            Err(self)
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;
        use crate::size::MAX_CLI_MIB;

        const BUDGET: u64 = MAX_CLI_MIB * MIB;

        /// The goal the production path actually builds, so the boundary cases below
        /// are pinned to the shipped constant rather than a restated literal.
        fn goal() -> BudgetBytes {
            BudgetBytes::mib(MAX_CLI_MIB)
        }

        /// Under budget → `Ok`, carrying the measured + budget bytes.
        #[test]
        fn under_budget_passes() {
            let ok = check_budget(MeasuredBytes(BUDGET - 1), goal()).expect("under budget");
            assert_eq!(ok.bytes, BUDGET - 1);
            assert_eq!(ok.budget_bytes, BUDGET);
        }

        /// Exactly at budget → `Ok` (inclusive budget; the boundary is a PASS).
        #[test]
        fn exactly_at_budget_passes() {
            let ok = check_budget(MeasuredBytes(BUDGET), goal()).expect("at budget is inclusive");
            assert_eq!(ok.bytes, BUDGET);
            assert_eq!(ok.budget_bytes, BUDGET);
        }

        /// Over budget → `Err` with the exact overage.
        #[test]
        fn over_budget_fails_with_exact_overage() {
            let over = check_budget(MeasuredBytes(BUDGET + 4096), goal()).expect_err("over budget");
            assert_eq!(over.bytes, BUDGET + 4096);
            assert_eq!(over.budget_bytes, BUDGET);
            assert_eq!(over.overage_bytes, 4096);
        }

        /// One byte over is still a FAIL — no silent slack at the boundary.
        #[test]
        fn one_byte_over_fails() {
            let over = check_budget(MeasuredBytes(BUDGET + 1), goal()).expect_err("one over");
            assert_eq!(over.overage_bytes, 1);
        }

        /// The goal constant is pinned to 40 MiB THROUGH the real comparator, not by
        /// restating a literal: 40 MiB fits and 40 MiB + 1 does not. Green iff
        /// `MAX_CLI_MIB == 40`, so it also catches an inverted comparison direction in
        /// [`check_budget`]; the operand PAIRING is held by the seal instead.
        #[test]
        fn goal_admits_forty_mib_and_rejects_one_byte_more() {
            check_budget(MeasuredBytes(40 * MIB), goal()).expect("40 MiB is within the goal");
            check_budget(MeasuredBytes(40 * MIB + 1), goal())
                .expect_err("40 MiB + 1 exceeds the goal");
        }
    }
}

use budget::{BudgetBytes, MeasuredBytes, check_budget};

/// Format bytes as MiB with two decimals (e.g. `33.14 MiB`).
fn mib(bytes: u64) -> String {
    format!("{:.2} MiB", bytes as f64 / MIB as f64)
}

/// The active Cargo target dir. Honors `CARGO_TARGET_DIR` (CI and the DL-167
/// gate redirect it); falls back to `<workspace>/target`. xtask is exempt from
/// the env-guard (it never ships), so a direct read is legitimate. Single-sourced
/// here so `size` and `reclaim` can never disagree about which tree they measure.
pub(crate) fn target_dir(workspace_root: &Path) -> PathBuf {
    std::env::var("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(|_| workspace_root.join("target"))
}

/// Locate the release `hylla` binary inside [`target_dir`].
fn release_binary_path(workspace_root: &Path) -> PathBuf {
    target_dir(workspace_root).join("release").join("hylla")
}

/// `cargo xtask size`: release-build the full `hylla` CLI, stat it, apply the
/// [`MAX_CLI_MIB`] regression tripwire, and report the slim-sidecar goal as a SKIP.
///
/// Fail-loud: an over-goal binary bails (non-zero exit) with the exact overage
/// pending explicit review/correction/rebaseline; a missing binary bails rather
/// than silently passing.
pub fn size(workspace_root: &Path) -> Result<()> {
    // `hylla-cli` gates nothing behind cargo features, so its DEFAULT build IS
    // the full shipped CLI the goal is measured against. `--all-features` would
    // over-scope it (every optional feature of every transitive dep), so it is
    // deliberately NOT passed. `--release` matches the shipped artifact.
    run("cargo", &["build", "--release", "-p", "hylla-cli"])?;

    let bin = release_binary_path(workspace_root);
    let meta = std::fs::metadata(&bin).with_context(|| {
        format!(
            "release `hylla` binary not found at {} — did `cargo build --release -p hylla-cli` \
             emit it?",
            bin.display()
        )
    })?;
    let measured = MeasuredBytes::of(&meta);
    let budget = BudgetBytes::mib(MAX_CLI_MIB);

    println!(
        "\nslim sidecar (≤{SLIM_SIDECAR_MIB} MiB): \x1b[33mSKIPPED — pending Q4 feature matrix\x1b[0m"
    );

    match check_budget(measured, budget) {
        Ok(ok) => {
            println!(
                "full CLI: \x1b[32mPASS\x1b[0m {} / current goal {} MiB ({} headroom)",
                mib(ok.bytes),
                MAX_CLI_MIB,
                mib(ok.budget_bytes - ok.bytes),
            );
            Ok(())
        }
        Err(over) => {
            eprintln!(
                "full CLI: \x1b[31mFAIL\x1b[0m {} / current goal {} MiB — over by {}",
                mib(over.bytes),
                MAX_CLI_MIB,
                mib(over.overage_bytes),
            );
            bail!(
                "hylla CLI is {} over the current {MAX_CLI_MIB} MiB measured goal \
                 (DL-111): diagnose the regression, correct avoidable bloat, or explicitly \
                 rebaseline when justified; never remove required functionality, weaken \
                 correctness/security, degrade UX, or serialize useful parallelism to hit the \
                 number",
                mib(over.overage_bytes),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// MiB formatting is stable + two-decimal.
    #[test]
    fn mib_formats_two_decimals() {
        assert_eq!(mib(MIB), "1.00 MiB");
        assert_eq!(mib(MIB + MIB / 2), "1.50 MiB");
    }
}
