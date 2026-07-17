//! xfile rust fixture: an imported name shadowed by a local binding inside a
//! function body — the import edge still resolves; the *occurrence* binds local.
use crate::internal::helper;

pub fn f() -> u32 {
    let helper = 3; // local binding shadows the import at this site
    helper
}
