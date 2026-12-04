//! The integration tests of `hylla-gdd`, in one test program so the crate links once.

mod anchor_contract_parity;
mod reingest;
mod reingest_falsification;
mod wal_home_stray_file;

/// The attaching kinds these folds re-parse Rust by: the outer attribute,
/// which is the item's.
pub(crate) fn rust_attaching() -> hylla_ingest::parser::Attaching {
    hylla_ingest::parser::Attaching::new([(
        "rust".to_owned(),
        std::collections::BTreeSet::from(["attribute_item".to_owned()]),
    )])
}
