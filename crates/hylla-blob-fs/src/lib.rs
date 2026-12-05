//! Content-addressed filesystem blob store for Hylla.
//!
//! Binary content (original doc bytes, rendered page images) never lives in
//! the graph — a graph
//! node only ever carries a `{hash, content_type, byte_len}` triple pointing
//! at bytes stored here, under `<root>/blobs/<sha256-hex>`.
//!
//! [`store::FsBlobStore`] implements the real `hylla_storage::BlobStore`
//! port trait against the real `hylla_model::BlobRef` — no parallel
//! look-alike types are exposed by this crate.

pub mod store;

pub use store::{BlobFsError, FsBlobStore};
