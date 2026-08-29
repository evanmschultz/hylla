//! Admission: will Hylla accept this declaration, and with what authority.
//!
//! Owns the pre-run gate — declared lagom policy loaded via `lagom_config::load` (NEVER raw
//! `toml`, which fail-opens a sealed allowlist), trust check, and refusal when a declared
//! guarantee is unenforceable on the target adapter. Enforces the declaration; states none.

use hylla_audit::AdmissionRecord;
use sha2::{Digest, Sha256};
use uuid::Uuid;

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

/// A root admission plus the ONE copy of its capability token.
///
/// The token is returned and never stored: [`AdmissionRecord::capability_hash`] holds only the
/// digest, so a lineage dump is not a credential dump. A caller that drops this token cannot
/// recover it — re-mint instead.
pub struct MintedCapability {
    /// Bearer token handed to the child. Distinct from `record.workflow_run_id`: the run id is
    /// a public join key and would be a guessable credential.
    pub token: String,
    /// The lineage row, ready for `AuditDb::record_admission`.
    pub record: AdmissionRecord,
}

/// Mint a ROOT admission — no parent, depth 0, lineage root = its own run id.
///
/// PURE: no clock, no store, no ambient randomness beyond the token draw, so the record's shape
/// is checkable without a database. Persisting is the caller's.
///
/// **Capabilities are REUSABLE as shipped: nothing here marks one consumed.** A caller needing
/// single-use must add that itself.
pub fn mint_root_admission(
    workflow_run_id: &str,
    definition_id: &str,
    created_ms: i64,
) -> MintedCapability {
    let token = Uuid::new_v4().to_string();
    let ancestry = serde_json::to_string(&[definition_id])
        .expect("a Vec<&str> is always representable as JSON");
    MintedCapability {
        record: AdmissionRecord {
            workflow_run_id: workflow_run_id.to_string(),
            root_workflow_run_id: workflow_run_id.to_string(),
            parent_workflow_run_id: None,
            parent_agent_run_id: None,
            depth: 0,
            definition_ancestry: ancestry,
            capability_hash: capability_hash(token.as_bytes()),
            created_ms,
        },
        token,
    }
}

#[cfg(test)]
mod tests {
    use super::{capability_hash, mint_root_admission};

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

    #[test]
    fn mint_root_admission_is_a_root() {
        let minted = mint_root_admission("wf-run-1", "def-a", 1_700_000_000_000);
        assert_eq!(minted.record.root_workflow_run_id, "wf-run-1");
        assert_eq!(minted.record.workflow_run_id, "wf-run-1");
        assert_eq!(minted.record.parent_workflow_run_id, None);
        assert_eq!(minted.record.parent_agent_run_id, None);
        assert_eq!(minted.record.depth, 0);
        assert_eq!(minted.record.created_ms, 1_700_000_000_000);
    }

    #[test]
    fn mint_root_admission_ancestry_round_trips_through_hostile_ids() {
        let hostile = r#"def-"a\b"#;
        let minted = mint_root_admission("wf-run-2", hostile, 0);
        let ancestry: Vec<String> = serde_json::from_str(&minted.record.definition_ancestry)
            .expect("ancestry must be valid JSON");
        assert_eq!(ancestry, vec![hostile.to_string()]);
    }

    #[test]
    fn mint_root_admission_stores_the_hash_of_the_returned_token() {
        let minted = mint_root_admission("wf-run-3", "def-a", 0);
        assert_eq!(
            minted.record.capability_hash,
            capability_hash(minted.token.as_bytes())
        );
    }

    #[test]
    fn mint_root_admission_token_is_not_the_run_id_and_never_repeats() {
        let first = mint_root_admission("wf-run-4", "def-a", 0);
        let second = mint_root_admission("wf-run-4", "def-a", 0);
        assert_ne!(first.token, "wf-run-4");
        assert_ne!(first.token, second.token);
        assert_ne!(first.record.capability_hash, second.record.capability_hash);
    }
}
