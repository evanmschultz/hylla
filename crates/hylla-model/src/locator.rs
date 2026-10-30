//! Locator bundle — the byte-range + region/file-hash contract every
//! Tier-1 (byte-addressable) node carries (SPEC §6.7.5).
//!
//! Byte range is authoritative; line/col are derived conveniences. The two
//! file-level hashes serve different jobs in the GDD drift gate: `region_hash`
//! anchors THIS locator's own span (the OCC concurrency anchor), while
//! `file_raw_hash`/`file_norm_hash` classify drift of the WHOLE file the
//! locator lives in — raw bytes gate byte-offset validity, normalized bytes
//! distinguish whitespace-only drift from real content drift. All three are
//! xxHash64 digests rendered as the canonical `{:016x}` lowercase-hex string
//! (`bage::hashing`'s cross-system contract) — `hylla-model` does not compute
//! hashes itself (that stays in `bage`/`hylla-ingest`), it only enforces that
//! whatever string arrives really is a well-formed xxHash64 digest, so a
//! malformed hash is caught at construction/deserialization time rather than
//! silently corrupting a later drift comparison.

use camino::Utf8PathBuf;
use serde::{Deserialize, Serialize};
use smol_str::SmolStr;
use thiserror::Error;

/// Errors constructing a [`HashHex`] from a candidate string.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum HashHexError {
    /// An xxHash64 `{:016x}` digest is always exactly 16 hex characters.
    #[error("xxHash64 hex string must be 16 characters, got {0}")]
    InvalidLength(usize),
    /// Any non-hex or uppercase character breaks the canonical `{:016x}`
    /// contract (Rust's `{:x}` formatter is always lowercase).
    #[error("xxHash64 hex string contains an invalid character: {0:?}")]
    InvalidChar(char),
}

/// A validated xxHash64 digest string in the canonical `{:016x}` form.
///
/// Newtype rather than a bare `String` so every locator field is guaranteed
/// well-formed the moment it exists — including across a serde boundary,
/// where `try_from`/`into` round through this same validation.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "SmolStr", into = "SmolStr")]
pub struct HashHex(SmolStr);

impl HashHex {
    /// Validates and wraps a candidate xxHash64 hex string.
    pub fn parse(value: impl Into<SmolStr>) -> Result<Self, HashHexError> {
        let value = value.into();
        if value.len() != 16 {
            return Err(HashHexError::InvalidLength(value.len()));
        }
        if let Some(c) = value
            .chars()
            .find(|c| !c.is_ascii_hexdigit() || c.is_ascii_uppercase())
        {
            return Err(HashHexError::InvalidChar(c));
        }
        Ok(Self(value))
    }

    /// Borrows the digest as a plain string.
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }
}

impl TryFrom<SmolStr> for HashHex {
    type Error = HashHexError;
    fn try_from(value: SmolStr) -> Result<Self, Self::Error> {
        Self::parse(value)
    }
}

impl From<HashHex> for SmolStr {
    fn from(value: HashHex) -> Self {
        value.0
    }
}

/// Errors validating a [`Locator`]'s internal consistency.
#[derive(Debug, Error, PartialEq, Eq)]
pub enum LocatorError {
    /// A byte range with `end_byte < start_byte` cannot correspond to any
    /// real span.
    #[error("byte range inverted: start={start} end={end}")]
    ByteRangeInverted { start: u64, end: u64 },
    /// A line range with `end_line < start_line` cannot correspond to any
    /// real span.
    #[error("line range inverted: start={start} end={end}")]
    LineRangeInverted { start: u32, end: u32 },
}

/// The universal-optional locator bundle carried by every Tier-1 node
/// (SPEC §6.7.5): where it lives in its file, plus the drift-detection
/// hashes the GDD edit leg needs to resolve an edit against a possibly
/// -changed file.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Locator {
    /// Repo-relative path of the file this locator points into.
    pub file_path: Utf8PathBuf,
    /// Start of the span, 0-based UTF-8 byte offset (authoritative).
    pub start_byte: u64,
    /// End of the span, 0-based UTF-8 byte offset, exclusive (authoritative).
    pub end_byte: u64,
    /// Start line, 1-based (derived convenience, not authoritative).
    pub start_line: u32,
    /// Start column, 0-based UTF-8 byte offset within the line.
    pub start_col: u32,
    /// End line, 1-based.
    pub end_line: u32,
    /// End column, 0-based UTF-8 byte offset within the line.
    pub end_col: u32,
    /// Per-node normalized content fingerprint — the OCC concurrency anchor
    /// for a GDD edit targeting this exact span.
    pub region_hash: HashHex,
    /// Whole-file hash of RAW bytes — the authoritative byte-offset-validity
    /// gate (any raw-byte change invalidates cached byte offsets).
    pub file_raw_hash: HashHex,
    /// Whole-file hash of NORMALIZED bytes — the drift classifier that tells
    /// whitespace-only drift (raw changed, norm unchanged) apart from real
    /// content drift (both changed).
    pub file_norm_hash: HashHex,
}

impl Locator {
    /// Checks that the byte and line ranges are non-inverted.
    ///
    /// Hash well-formedness is already enforced by [`HashHex`] at
    /// construction, so this only needs to check the range fields that a
    /// bare struct literal could otherwise set inconsistently.
    pub fn validate(&self) -> Result<(), LocatorError> {
        if self.end_byte < self.start_byte {
            return Err(LocatorError::ByteRangeInverted {
                start: self.start_byte,
                end: self.end_byte,
            });
        }
        if self.end_line < self.start_line {
            return Err(LocatorError::LineRangeInverted {
                start: self.start_line,
                end: self.end_line,
            });
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    fn locator(start_byte: u64, end_byte: u64, start_line: u32, end_line: u32) -> Locator {
        Locator {
            file_path: Utf8PathBuf::from("src/lib.rs"),
            start_byte,
            end_byte,
            start_line,
            start_col: 0,
            end_line,
            end_col: 1,
            region_hash: HashHex::parse("ef46db3751d8e999").unwrap(),
            file_raw_hash: HashHex::parse("ea797be75ac87c05").unwrap(),
            file_norm_hash: HashHex::parse("eff696b098387009").unwrap(),
        }
    }

    #[test]
    fn hash_hex_accepts_bage_parity_vectors() {
        // Parity vectors pinned by bage's `hashing::xxhasher_matches_go_parity_vectors`.
        assert!(HashHex::parse("ef46db3751d8e999").is_ok());
        assert!(HashHex::parse("5215e13b207d6d8c").is_ok());
    }

    #[test]
    fn hash_hex_rejects_wrong_length() {
        let err = HashHex::parse("abc").unwrap_err();
        assert_eq!(err, HashHexError::InvalidLength(3));
    }

    #[test]
    fn hash_hex_rejects_uppercase_and_non_hex() {
        assert_eq!(
            HashHex::parse("EF46DB3751D8E999").unwrap_err(),
            HashHexError::InvalidChar('E')
        );
        assert_eq!(
            HashHex::parse("zf46db3751d8e999").unwrap_err(),
            HashHexError::InvalidChar('z')
        );
    }

    #[test]
    fn hash_hex_round_trips_through_serde() {
        let h = HashHex::parse("ef46db3751d8e999").unwrap();
        let json = serde_json::to_string(&h).unwrap();
        assert_eq!(json, "\"ef46db3751d8e999\"");
        let back: HashHex = serde_json::from_str(&json).unwrap();
        assert_eq!(back, h);
    }

    #[test]
    fn hash_hex_deserialize_rejects_malformed_json_string() {
        let err = serde_json::from_str::<HashHex>("\"nope\"");
        assert!(err.is_err());
    }

    #[test]
    fn valid_locator_passes_validate() {
        assert!(locator(0, 10, 1, 1).validate().is_ok());
    }

    #[test]
    fn inverted_byte_range_is_rejected() {
        let err = locator(10, 5, 1, 1).validate().unwrap_err();
        assert_eq!(err, LocatorError::ByteRangeInverted { start: 10, end: 5 });
    }

    #[test]
    fn inverted_line_range_is_rejected() {
        let err = locator(0, 10, 5, 1).validate().unwrap_err();
        assert_eq!(err, LocatorError::LineRangeInverted { start: 5, end: 1 });
    }
}
