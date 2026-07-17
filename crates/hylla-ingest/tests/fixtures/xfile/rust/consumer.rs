//! xfile rust fixture: plain import, aliased import, and glob import, plus a
//! local shadow of the imported `widget` (a deterministic local-binding-wins
//! site for later occurrence-resolution tests).
use crate::api::widget;
use crate::internal::helper as h;
use crate::api::*;

pub fn run() -> u32 {
    let widget = 5; // shadows the imported `widget` at this site
    widget + h()
}
