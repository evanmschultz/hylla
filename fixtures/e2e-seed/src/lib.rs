//! The tree `--seed-fixture` ingests to give the Playwright tier a populated
//! corpus.
//!
//! Standalone by requirement, not by taste: a language server reads a COPY of
//! the ingest root alone, so a seed that inherited workspace keys or named a
//! registry dependency would be unloadable in that copy and the seeding ingest
//! would only ever run out its deadline.
//!
//! Three modules in a chain — `report` calls `pricing` calls `inventory` — so
//! the seeded graph carries cross-file `calls` edges rather than three
//! unconnected files.

pub mod inventory;
pub mod pricing;
pub mod report;

use inventory::Inventory;
use pricing::Discount;
use report::Report;

/// Lines at or below this many units are flagged by [`summarize`].
pub const LOW_STOCK_THRESHOLD: u32 = 5;

/// The report for `inventory` at `discount`, at the shipped threshold.
pub fn summarize(inventory: &Inventory, discount: Discount) -> Report {
    report::build(inventory, discount, LOW_STOCK_THRESHOLD)
}

/// The report for the sample stock list, undiscounted.
pub fn sample_report() -> Report {
    summarize(&inventory::sample_inventory(), Discount::none())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_sample_report_flags_the_low_line() {
        let report = sample_report();
        assert_eq!(report.low_stock, vec!["HYL-2"]);
        assert_eq!(report.lines.len(), 3);
    }

    #[test]
    fn a_discount_lowers_the_sample_total() {
        let full = sample_report().total_cents;
        let cut = summarize(
            &inventory::sample_inventory(),
            Discount::basis_points(2_500),
        )
        .total_cents;
        assert!(cut < full, "{cut} !< {full}");
    }
}
