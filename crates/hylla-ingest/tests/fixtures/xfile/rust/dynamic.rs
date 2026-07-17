//! xfile rust fixture: trait-object dispatch — the concrete `Handler` impl is
//! chosen at runtime, so a static resolver cannot bind the call target
//! (expected-AMBIGUOUS: dynamic_dispatch).
pub trait Handler {
    fn handle(&self) -> u32;
}

pub fn dispatch(h: &dyn Handler) -> u32 {
    h.handle()
}
