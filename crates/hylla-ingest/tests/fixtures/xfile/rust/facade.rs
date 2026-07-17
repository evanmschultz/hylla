//! xfile rust fixture: re-exports `helper` again through `api` (hop 2 of 2) —
//! resolution must chase the chain facade -> api -> internal.
pub use crate::api::helper;
