//! xfile rust fixture: same-name `helper` in a DIFFERENT file — resolution
//! must select by the `use` path, never collapse onto this distractor.
pub fn helper() -> u32 {
    99
}
