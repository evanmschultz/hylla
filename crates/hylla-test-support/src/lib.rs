//! Shared test substrate for every `hylla-storage`-adapter crate.
//!
//! Two Storage adapters (`hylla-storage-turso`, and later `hylla-storage-dgraph`)
//! must behave identically against the `Storage` port (SPEC: ONE trait, BOTH
//! adapters). Rather than each adapter crate hand-rolling its own assertions
//! for atomicity/no-silent-caps/versioning and drifting out of sync, this
//! crate holds ONE executable [`contract::storage_contract_suite`] every
//! adapter runs against its own real backend. It also holds the real-data
//! fixture builders the suite (and adapter-specific tests) share, and a
//! container-bootstrap helper for the Wave 6 DGraph tier.
//!
//! Per the workspace test policy, nothing here is a behavioral mock of a
//! specific adapter: the fixtures are real (if minimal) domain values, and
//! the crate's own self-test (see `tests/self_test.rs`) proves the suite
//! against a from-scratch, fully-functional in-memory `Storage` — not a
//! stub that fakes a `Storage`-shaped API.

pub mod containers;
pub mod contract;
pub mod fixtures;

pub use contract::storage_contract_suite;
