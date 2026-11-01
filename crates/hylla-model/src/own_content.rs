//! Own-byte identity is separate from the locator-based source-placement guard.

use std::ops::Range;

use serde::{Deserialize, Serialize};
use thiserror::Error;
use xxhash_rust::xxh64::xxh64;

use crate::HashHex;

/// A change key for exact unit bytes, without source path or placement.
///
/// This key is not evidence that a locator still addresses the same source.
/// A missing key means unknown, not unchanged. Containers require the direct
/// semantic children's ranges; interstitial pieces and annotations stay owned.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct OwnContentFingerprint(HashHex);

/// A child range cannot be removed unless it addresses the supplied unit.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum OwnContentError {
    /// An inverted or out-of-bounds range has no corresponding source bytes.
    #[error("child range {start}..{end} is invalid for a unit of {unit_len} bytes")]
    InvalidChildRange {
        start: usize,
        end: usize,
        unit_len: usize,
    },
    /// Direct semantic children must not claim the same byte twice.
    #[error("direct child range starting at {start} overlaps the preceding end {previous_end}")]
    OverlappingChildren { start: usize, previous_end: usize },
}

impl OwnContentFingerprint {
    /// Exact bytes prevent whitespace edits from masquerading as unchanged.
    #[must_use]
    pub fn from_unit_bytes(bytes: &[u8]) -> Self {
        Self(
            HashHex::parse(format!("{:016x}", xxh64(bytes, 0)))
                .expect("xxh64 renders as 16 lowercase-hex chars"),
        )
    }

    /// Only direct semantic children leave the container's change key.
    ///
    /// Ranges are relative to these exact unit bytes, not to the whole file.
    /// The producer must establish semantic ownership and resolve and verify
    /// locator-only source before calling this method. Hash syntax alone does
    /// not establish that a source region is current.
    pub fn from_container_bytes(
        bytes: &[u8],
        direct_semantic_children: &[Range<usize>],
    ) -> Result<Self, OwnContentError> {
        let mut children = direct_semantic_children.to_vec();
        for child in &children {
            if child.start > child.end || child.end > bytes.len() {
                return Err(OwnContentError::InvalidChildRange {
                    start: child.start,
                    end: child.end,
                    unit_len: bytes.len(),
                });
            }
        }
        if children.is_empty() {
            return Ok(Self::from_unit_bytes(bytes));
        }
        children.sort_unstable_by_key(|child| (child.start, child.end));
        let mut own = b"hylla:container-own-spans:1\0".to_vec();
        let mut previous_end = 0;
        for child in children {
            if child.start < previous_end {
                return Err(OwnContentError::OverlappingChildren {
                    start: child.start,
                    previous_end,
                });
            }
            let span = &bytes[previous_end..child.start];
            own.extend_from_slice(&(span.len() as u64).to_le_bytes());
            own.extend_from_slice(span);
            previous_end = child.end;
        }
        let span = &bytes[previous_end..];
        own.extend_from_slice(&(span.len() as u64).to_le_bytes());
        own.extend_from_slice(span);
        Ok(Self::from_unit_bytes(&own))
    }

    /// The durable digest has the same canonical form as the other model hashes.
    #[must_use]
    pub fn as_hash(&self) -> &HashHex {
        &self.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_unit_bytes_and_fragments_have_independent_keys() {
        let whole = OwnContentFingerprint::from_unit_bytes(b"alpha beta");
        let first = OwnContentFingerprint::from_unit_bytes(b"alpha");
        let second = OwnContentFingerprint::from_unit_bytes(b" beta");
        assert_ne!(whole, first);
        assert_ne!(whole, second);
        assert_ne!(first, second);
        assert_ne!(first, OwnContentFingerprint::from_unit_bytes(b"alpha "));
        assert_eq!(first, OwnContentFingerprint::from_unit_bytes(b"alpha"));
    }

    #[test]
    fn child_edits_and_size_changes_preserve_only_the_owners_key() {
        let before =
            OwnContentFingerprint::from_container_bytes(b"{aaa;bbb}", &[1..4, 5..8]).unwrap();
        let after =
            OwnContentFingerprint::from_container_bytes(b"{longer;new}", &[8..11, 1..7]).unwrap();
        assert_eq!(before, after);
        assert_ne!(before, OwnContentFingerprint::from_unit_bytes(b"{;}"));
        assert_ne!(
            before,
            OwnContentFingerprint::from_container_bytes(b"{aaa!bbb}", &[1..4, 5..8]).unwrap()
        );
    }

    #[test]
    fn retained_span_boundaries_distinguish_container_structure() {
        assert_ne!(
            OwnContentFingerprint::from_container_bytes(b"aXbc", &[1..2]).unwrap(),
            OwnContentFingerprint::from_container_bytes(b"abYc", &[2..3]).unwrap(),
        );
    }

    #[test]
    fn no_child_means_all_bytes_including_annotations_are_owned() {
        let bytes = b"#[tag]\nfn f() {}\n";
        assert_eq!(
            OwnContentFingerprint::from_container_bytes(bytes, &[]).unwrap(),
            OwnContentFingerprint::from_unit_bytes(bytes)
        );
        assert_ne!(
            OwnContentFingerprint::from_unit_bytes(bytes),
            OwnContentFingerprint::from_unit_bytes(b"#[other]\nfn f() {}\n")
        );
    }

    #[test]
    fn invalid_child_ranges_fail_instead_of_hashing_a_fallback() {
        for range in [4..3, 0..6, usize::MAX..usize::MAX] {
            assert!(matches!(
                OwnContentFingerprint::from_container_bytes(b"12345", &[range]),
                Err(OwnContentError::InvalidChildRange { .. })
            ));
        }
        assert!(matches!(
            OwnContentFingerprint::from_container_bytes(b"12345", &[1..4, 3..5]),
            Err(OwnContentError::OverlappingChildren { .. })
        ));
    }

    #[test]
    fn wire_roundtrip_preserves_known_and_unknown_without_inventing_a_key() {
        let key = OwnContentFingerprint::from_unit_bytes(b"unit");
        let json = serde_json::to_string(&Some(&key)).unwrap();
        let known: Option<OwnContentFingerprint> = serde_json::from_str(&json).unwrap();
        assert_eq!(known, Some(key));
        let unknown: Option<OwnContentFingerprint> = serde_json::from_str("null").unwrap();
        assert_eq!(unknown, None);
        assert!(serde_json::from_str::<OwnContentFingerprint>("\"not-a-hash\"").is_err());
    }
}
