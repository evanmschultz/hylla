//! Admission: will Hylla accept this declaration, and with what authority.
//!
//! Owns the pre-run gate — declared lagom policy loaded via `lagom_config::load` (NEVER raw
//! `toml`, which fail-opens a sealed allowlist), trust check, and refusal when a declared
//! guarantee is unenforceable on the target adapter. Enforces the declaration; states none.

use sha2::{Digest, Sha256};

/// The ONE capability-hash definition: SHA-256, lowercase hex, 64 chars.
///
/// Mint and admit both read THIS. A second definition desynchronises producer from verifier —
/// a token that mints fine and never admits.
///
/// Unforgeability rests on the TOOL ALLOWLIST (DL-186), not on this digest. The hash names a
/// capability; it does not gate one. A reader who assumes the boundary lives here will build
/// an authority check that a caller supplying its own preimage walks straight through.
pub fn capability_hash(input: &[u8]) -> String {
    let mut hasher = Sha256::new();
    hasher.update(input);
    hasher
        .finalize()
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::capability_hash;

    const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    #[test]
    fn capability_hash_matches_published_vectors() {
        assert_eq!(capability_hash(b""), EMPTY_SHA256);
        assert_eq!(capability_hash(b"abc"), ABC_SHA256);
    }

    #[test]
    fn capability_hash_is_lowercase_hex_64() {
        let digest = capability_hash(b"hylla-capability");
        assert_eq!(digest.len(), 64);
        let lowercase_hex = digest
            .chars()
            .all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase());
        assert!(lowercase_hex, "{digest}");
    }

    #[test]
    fn capability_hash_separates_distinct_inputs() {
        assert_ne!(capability_hash(b"agent-a"), capability_hash(b"agent-b"));
    }

    #[test]
    fn capability_hash_does_not_leak_preimage() {
        let mut state: u64 = 0x2545_F491_4F6C_DD1D;
        let input: Vec<u8> = (0..4096)
            .map(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 24) as u8
            })
            .collect();
        let leading: String = input[..8].iter().map(|b| format!("{b:02x}")).collect();
        assert!(!capability_hash(&input).contains(&leading));
    }
}
