//! Shared test substrate for the `Storage` port and its adapter crate.
//!
//! `Storage` is a trait-as-port (SPEC-planned seam); the shipped adapter is
//! embedded libsql (`hylla-storage-libsql`, in-process, Docker-free).
//! Rather than the adapter crate hand-rolling its own assertions for
//! atomicity/no-silent-caps/versioning, this crate holds ONE executable
//! [`contract::storage_contract_suite`] the adapter runs against its own real
//! backend — proving the port contract by construction and keeping any future
//! adapter honest to the same behavior. It also holds the real-data fixture
//! builders the suite (and adapter tests) share.
//!
//! Per the workspace test policy, nothing here is a behavioral mock of the
//! adapter: the fixtures are real (if minimal) domain values, and the crate's
//! own self-test (see `tests/self_test.rs`) proves the suite against a
//! from-scratch, fully-functional in-memory `Storage` — not a stub that fakes
//! a `Storage`-shaped API.

pub mod contract;
pub mod fixture_server;
pub mod fixtures;

pub use contract::storage_contract_suite;
pub use fixtures::embed_content_declaration;
