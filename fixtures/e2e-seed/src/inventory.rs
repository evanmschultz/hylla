//! The leaf of the fixture's dependency chain: it calls nothing above itself,
//! so it is where a `calls` edge can only point inward.

/// One line of stock.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Item {
    /// Stable identifier used as the join key everywhere else.
    pub sku: String,
    /// Whole units on hand.
    pub on_hand: u32,
    /// Price in the smallest currency unit, so no rounding is implied.
    pub unit_cents: u64,
}

impl Item {
    /// Builds a line of stock.
    pub fn new(sku: &str, on_hand: u32, unit_cents: u64) -> Self {
        Self {
            sku: sku.to_owned(),
            on_hand,
            unit_cents,
        }
    }

    /// Value of everything on hand for this line.
    pub fn extended_cents(&self) -> u64 {
        self.unit_cents * u64::from(self.on_hand)
    }

    /// Whether the line can satisfy a request of `wanted` units.
    pub fn covers(&self, wanted: u32) -> bool {
        self.on_hand >= wanted
    }
}

/// A whole stock list, kept in insertion order so reports are reproducible.
#[derive(Debug, Default, Clone)]
pub struct Inventory {
    items: Vec<Item>,
}

impl Inventory {
    /// An empty stock list.
    pub fn new() -> Self {
        Self { items: Vec::new() }
    }

    /// Appends a line, replacing any earlier line with the same sku so a
    /// caller's repeated load is idempotent rather than doubling stock.
    pub fn upsert(&mut self, item: Item) {
        match self.items.iter_mut().find(|held| held.sku == item.sku) {
            Some(held) => *held = item,
            None => self.items.push(item),
        }
    }

    /// The line for `sku`, if the list carries one.
    pub fn find(&self, sku: &str) -> Option<&Item> {
        self.items.iter().find(|item| item.sku == sku)
    }

    /// Every line, in insertion order.
    pub fn items(&self) -> &[Item] {
        &self.items
    }

    /// How many lines the list carries.
    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// Whether the list carries no lines.
    pub fn is_empty(&self) -> bool {
        self.items.is_empty()
    }

    /// Value of the whole list.
    pub fn total_cents(&self) -> u64 {
        self.items.iter().map(Item::extended_cents).sum()
    }

    /// Lines at or below `threshold` units, in insertion order.
    pub fn below(&self, threshold: u32) -> Vec<&Item> {
        self.items
            .iter()
            .filter(|item| item.on_hand <= threshold)
            .collect()
    }
}

/// A small stock list with a deliberate low-stock line, so a report built from
/// it exercises both arms without the caller constructing state by hand.
pub fn sample_inventory() -> Inventory {
    let mut inventory = Inventory::new();
    inventory.upsert(Item::new("HYL-1", 12, 450));
    inventory.upsert(Item::new("HYL-2", 3, 1_200));
    inventory.upsert(Item::new("HYL-3", 40, 99));
    inventory
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn upsert_replaces_rather_than_duplicating() {
        let mut inventory = Inventory::new();
        inventory.upsert(Item::new("HYL-1", 1, 100));
        inventory.upsert(Item::new("HYL-1", 5, 100));
        assert_eq!(inventory.len(), 1);
        assert_eq!(inventory.find("HYL-1").map(|item| item.on_hand), Some(5));
    }

    #[test]
    fn totals_extend_each_line() {
        assert_eq!(
            sample_inventory().total_cents(),
            12 * 450 + 3 * 1_200 + 40 * 99
        );
    }

    #[test]
    fn below_selects_the_low_line() {
        let inventory = sample_inventory();
        let low: Vec<&str> = inventory
            .below(5)
            .into_iter()
            .map(|item| item.sku.as_str())
            .collect();
        assert_eq!(low, vec!["HYL-2"]);
    }
}
