//! xfile rust fixture: import cycle half B (B imports A) — the resolver must
//! terminate on the cycle instead of looping.
use crate::cycle_a::alpha;

pub fn beta() -> u32 {
    2
}
