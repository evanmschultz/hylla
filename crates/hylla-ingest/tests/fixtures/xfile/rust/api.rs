//! xfile rust fixture: defines `widget`, re-exports `helper` (hop 1 of 2).
pub use crate::internal::helper;

pub fn widget() -> u32 {
    2
}
