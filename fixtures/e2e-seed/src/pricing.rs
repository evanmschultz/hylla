//! Middle of the chain: every function here calls into `inventory`, so the
//! fixture carries `calls` edges that cross a file boundary in one direction.

use crate::inventory::{Inventory, Item};

/// A proportional reduction, held in basis points so the arithmetic stays
/// integral and a report never depends on float formatting.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Discount {
    basis_points: u64,
}

impl Discount {
    /// No reduction.
    pub fn none() -> Self {
        Self { basis_points: 0 }
    }

    /// A reduction of `basis_points`, saturating at the whole price.
    pub fn basis_points(basis_points: u64) -> Self {
        Self {
            basis_points: basis_points.min(10_000),
        }
    }

    /// `cents` after the reduction.
    pub fn apply(self, cents: u64) -> u64 {
        cents - (cents * self.basis_points) / 10_000
    }
}

/// What a request for `wanted` units of one line costs, or why it cannot be met.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Quote {
    /// The line can be met, at this price after any reduction.
    Priced {
        /// The line quoted.
        sku: String,
        /// Price in the smallest currency unit.
        cents: u64,
    },
    /// The list carries no line with that sku.
    Unknown {
        /// The sku asked for.
        sku: String,
    },
    /// The line exists but holds fewer units than were wanted.
    Short {
        /// The line asked for.
        sku: String,
        /// Units actually on hand.
        on_hand: u32,
    },
}

impl Quote {
    /// The price, when the quote carries one.
    pub fn cents(&self) -> Option<u64> {
        match self {
            Quote::Priced { cents, .. } => Some(*cents),
            Quote::Unknown { .. } | Quote::Short { .. } => None,
        }
    }

    /// Whether the quote can be filled as asked.
    pub fn is_priced(&self) -> bool {
        self.cents().is_some()
    }
}

/// Price of `wanted` units of `sku` against `inventory`, after `discount`.
pub fn quote(inventory: &Inventory, sku: &str, wanted: u32, discount: Discount) -> Quote {
    let Some(item) = inventory.find(sku) else {
        return Quote::Unknown {
            sku: sku.to_owned(),
        };
    };
    if !item.covers(wanted) {
        return Quote::Short {
            sku: sku.to_owned(),
            on_hand: item.on_hand,
        };
    }
    Quote::Priced {
        sku: sku.to_owned(),
        cents: discount.apply(line_cents(item, wanted)),
    }
}

/// Undiscounted price of `wanted` units of one line.
pub fn line_cents(item: &Item, wanted: u32) -> u64 {
    item.unit_cents * u64::from(wanted)
}

/// The whole list's value after `discount`.
pub fn discounted_total(inventory: &Inventory, discount: Discount) -> u64 {
    discount.apply(inventory.total_cents())
}

/// Quotes one unit of every line, in list order.
pub fn quote_each(inventory: &Inventory, discount: Discount) -> Vec<Quote> {
    inventory
        .items()
        .iter()
        .map(|item| quote(inventory, &item.sku, 1, discount))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::inventory::sample_inventory;

    #[test]
    fn an_absent_sku_is_unknown_not_zero() {
        let quote = quote(&sample_inventory(), "HYL-404", 1, Discount::none());
        assert_eq!(
            quote,
            Quote::Unknown {
                sku: "HYL-404".to_owned()
            }
        );
        assert!(!quote.is_priced());
    }

    #[test]
    fn wanting_more_than_stock_is_short() {
        assert_eq!(
            quote(&sample_inventory(), "HYL-2", 9, Discount::none()),
            Quote::Short {
                sku: "HYL-2".to_owned(),
                on_hand: 3
            }
        );
    }

    #[test]
    fn a_discount_reduces_the_line() {
        let quote = quote(
            &sample_inventory(),
            "HYL-1",
            2,
            Discount::basis_points(1_000),
        );
        assert_eq!(quote.cents(), Some(810));
    }

    #[test]
    fn a_discount_never_exceeds_the_price() {
        assert_eq!(Discount::basis_points(99_999).apply(450), 0);
    }

    #[test]
    fn every_line_is_quoted_in_order() {
        let quotes = quote_each(&sample_inventory(), Discount::none());
        assert_eq!(quotes.len(), 3);
        assert!(quotes.iter().all(Quote::is_priced));
    }
}
