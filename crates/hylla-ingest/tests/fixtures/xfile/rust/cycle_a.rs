//! xfile rust fixture: import cycle half A (A imports B).
use crate::cycle_b::beta;

pub fn alpha() -> u32 {
    beta() + 1
}
