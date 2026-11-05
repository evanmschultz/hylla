//! Canonical public declaration identity, independent of configuration resolution.

use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

/// Resolved public fields only. Credential values must never enter this representation.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct BoardEmbeddingIdentity(BTreeMap<String, String>);

impl BoardEmbeddingIdentity {
    pub fn from_public_fields(fields: BTreeMap<String, String>) -> Self {
        Self(fields)
    }

    /// Two seeded 128-bit fingerprints bind the canonical public field map.
    /// This is an identity check, not a cryptographic authenticity proof.
    pub fn declaration_digest(&self) -> String {
        let bytes = serde_json::to_vec(&self.0).expect("string maps serialize");
        format!(
            "{:032x}{:032x}",
            xxhash_rust::xxh3::xxh3_128_with_seed(&bytes, 0),
            xxhash_rust::xxh3::xxh3_128_with_seed(&bytes, 1)
        )
    }
}
