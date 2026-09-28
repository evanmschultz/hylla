//! The `BlobStore` port — content-addressed storage for bytes that must
//! never live in the graph itself (SPEC §6.6.6; see [`hylla_model::BlobRef`]
//! for the reference shape this trait produces/consumes).
//!
//! Original doc bytes and rendered page images are large and opaque to the
//! graph — putting them in a graph node predicate is exactly the "bytes in
//! the graph" prohibition `hylla_model::BlobRef`'s module doc calls out.
//! `hylla-blob-fs` is the first (filesystem, `<root>/blobs/<sha256>`)
//! implementation of this trait; the trait itself lives here, next to
//! `Storage`, because both are storage-layer ports a caller typically holds
//! together (`Arc<dyn Storage>` + `Arc<dyn BlobStore>`).

use async_trait::async_trait;
use hylla_model::BlobRef;

use crate::error::StorageError;

/// Content-addressed blob storage: put bytes once, get them back by their
/// content hash, or check presence without fetching the bytes.
///
/// `Send + Sync` for the same reason as [`crate::traits::Storage`] — held
/// behind an `Arc<dyn BlobStore>` across the async runtime.
#[async_trait]
pub trait BlobStore: Send + Sync {
    /// Stores `bytes`, returning the resulting content-addressed reference.
    ///
    /// Adapters MUST dedupe: storing the same bytes twice returns a
    /// [`BlobRef`] with the same `hash` and does not write a second copy —
    /// this is a property of content addressing, not an optimization a
    /// caller opts into.
    async fn put(&self, bytes: &[u8], content_type: &str) -> Result<BlobRef, StorageError>;

    /// Fetches the bytes previously stored under `hash`.
    ///
    /// # Errors
    /// Returns [`StorageError::BlobNotFound`] if no blob exists under
    /// `hash` — never an empty `Vec<u8>` standing in for "missing".
    async fn get(&self, hash: &str) -> Result<Vec<u8>, StorageError>;

    /// Checks whether a blob exists under `hash`, without fetching its
    /// bytes — lets an ingest path skip re-hashing/re-storing content it has
    /// already put.
    async fn has(&self, hash: &str) -> Result<bool, StorageError>;
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Trait-object-safety proof — see the equivalent test in `traits.rs`
    /// for why this is asserted as a compile-time function signature rather
    /// than a runtime assertion.
    fn _assert_blob_store_is_object_safe(_store: &dyn BlobStore) {}

    fn _assert_arc_dyn_blob_store_is_send_sync() {
        fn assert_send_sync<T: Send + Sync>() {}
        assert_send_sync::<std::sync::Arc<dyn BlobStore>>();
    }
}
