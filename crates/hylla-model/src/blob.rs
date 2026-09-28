//! `BlobRef` — the content-addressed blob-reference triple (SPEC §6.6.6).
//!
//! Binary content (original doc bytes, rendered page images) must never live
//! in the graph itself — the same "no bytes in the graph" prohibition that
//! rules out a JSON-blob `enrichment_metadata` predicate. Graph nodes carry
//! only `{hash, content_type, byte_len}`; the actual bytes live in a
//! `BlobStore` (content-addressed, `<root>/blobs/<hash>`) that `hylla-blob-fs`
//! implements. This type is the pure reference shape shared by every crate
//! that needs to point at a blob without depending on the blob store itself.

use serde::{Deserialize, Serialize};
use smol_str::SmolStr;
use thiserror::Error;

use crate::node::Validate;

/// Errors validating a [`BlobRef`].
#[derive(Debug, Error, PartialEq, Eq)]
pub enum BlobError {
    /// A blob is identified by its content hash; an empty hash cannot
    /// address anything in a content-addressed store.
    #[error("blob hash must not be empty")]
    EmptyHash,
    /// Required so consumers (e.g. the FE, MCP page-image serving) know how
    /// to interpret the bytes without sniffing them.
    #[error("blob content_type must not be empty")]
    EmptyContentType,
}

/// A reference to content-addressed bytes stored outside the graph.
///
/// `hash` is the content-addressing key (sha256 hex per `hylla-blob-fs`'s
/// `<root>/blobs/<sha256>` layout); `byte_len` is reported so a consumer can
/// budget a fetch without a round trip, matching the no-silent-caps
/// discipline applied to blob reads elsewhere in the system.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct BlobRef {
    /// Content-addressing hash of the blob (sha256 hex).
    pub hash: SmolStr,
    /// MIME type of the blob's bytes (e.g. `application/pdf`, `image/png`).
    pub content_type: SmolStr,
    /// Exact byte length of the blob.
    pub byte_len: u64,
}

impl Validate for BlobRef {
    type Error = BlobError;

    fn validate(&self) -> Result<(), BlobError> {
        if self.hash.is_empty() {
            return Err(BlobError::EmptyHash);
        }
        if self.content_type.is_empty() {
            return Err(BlobError::EmptyContentType);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn blob() -> BlobRef {
        BlobRef {
            hash: SmolStr::from("deadbeef"),
            content_type: SmolStr::from("application/pdf"),
            byte_len: 1024,
        }
    }

    #[test]
    fn well_formed_blob_ref_validates() {
        assert!(blob().validate().is_ok());
    }

    #[test]
    fn empty_hash_is_rejected() {
        let mut b = blob();
        b.hash = SmolStr::default();
        assert_eq!(b.validate().unwrap_err(), BlobError::EmptyHash);
    }

    #[test]
    fn empty_content_type_is_rejected() {
        let mut b = blob();
        b.content_type = SmolStr::default();
        assert_eq!(b.validate().unwrap_err(), BlobError::EmptyContentType);
    }
}
