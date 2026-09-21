//! Top of the chain: it calls `pricing`, which calls `inventory`, so the
//! fixture's `calls` edges span three files and two hops rather than one.

use crate::inventory::Inventory;
use crate::pricing::{discounted_total, quote_each, Discount, Quote};

/// A rendered stock report.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Report {
    /// One line per stock line, in list order.
    pub lines: Vec<String>,
    /// Value of the whole list after the reduction the report was built with.
    pub total_cents: u64,
    /// Skus at or below the low-stock threshold, in list order.
    pub low_stock: Vec<String>,
}

impl Report {
    /// The report as text, one line each and the total last.
    pub fn render(&self) -> String {
        let mut out = self.lines.join("\n");
        out.push('\n');
        out.push_str(&format!("total {}", format_cents(self.total_cents)));
        out
    }

    /// Whether any line is at or below the low-stock threshold.
    pub fn has_low_stock(&self) -> bool {
        !self.low_stock.is_empty()
    }
}

/// Builds the report for `inventory` at `discount`, flagging lines at or below
/// `low_threshold` units.
pub fn build(inventory: &Inventory, discount: Discount, low_threshold: u32) -> Report {
    let lines = quote_each(inventory, discount)
        .iter()
        .map(describe_quote)
        .collect();
    let low_stock = inventory
        .below(low_threshold)
        .into_iter()
        .map(|item| item.sku.clone())
        .collect();
    Report {
        lines,
        total_cents: discounted_total(inventory, discount),
        low_stock,
    }
}

/// One quote as a line of the report.
pub fn describe_quote(quote: &Quote) -> String {
    match quote {
        Quote::Priced { sku, cents } => format!("{sku} {}", format_cents(*cents)),
        Quote::Unknown { sku } => format!("{sku} unknown"),
        Quote::Short { sku, on_hand } => format!("{sku} short ({on_hand} on hand)"),
    }
}

/// Cents as a decimal amount, so a report never depends on float formatting.
pub fn format_cents(cents: u64) -> String {
    format!("{}.{:02}", cents / 100, cents % 100)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::sample_inventory;

    #[test]
    fn a_report_carries_one_line_per_stock_line() {
        let report = build(&sample_inventory(), Discount::none(), 5);
        assert_eq!(report.lines.len(), 3);
        assert_eq!(report.low_stock, vec!["HYL-2"]);
        assert!(report.has_low_stock());
    }

    #[test]
    fn a_threshold_below_every_line_flags_nothing() {
        let report = build(&sample_inventory(), Discount::none(), 0);
        assert!(!report.has_low_stock());
    }

    #[test]
    fn cents_render_with_two_places() {
        assert_eq!(format_cents(5), "0.05");
        assert_eq!(format_cents(450), "4.50");
    }

    #[test]
    fn the_rendered_report_ends_with_its_total() {
        let report = build(&sample_inventory(), Discount::none(), 5);
        let rendered = report.render();
        assert!(rendered.ends_with(&format!("total {}", format_cents(report.total_cents))));
    }
}
