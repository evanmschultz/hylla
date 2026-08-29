//! Root admission: mint the capability a run carries, and record its lineage.
//!
//! [`capability_hash`] is the ONE digest mint and admit share. [`mint_root_admission`] builds a
//! [`MintedCapability`] with no store and no clock; [`mint_and_record_root`] persists the lineage
//! row first, so a live capability is always attributable.
//!
//! NOT BUILT HERE, and nothing on this path substitutes for it: the pre-run authority gate —
//! declared-policy load, trust check, refusal when a declared guarantee is unenforceable on the
//! target adapter. Minting a capability decides nothing about whether a run may proceed.

use hylla_audit::{AdmissionRecord, AuditDb, AuditError};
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
///
/// The graph scope is REQUIRED, never inferred: a capability minted without one is a capability
/// an admit-time comparison can never narrow.
pub fn mint_root_admission(
    workflow_run_id: &str,
    definition_id: &str,
    artifact_id: &str,
    branch: &str,
    snapshot: i64,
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
            artifact_id: artifact_id.to_string(),
            branch: branch.to_string(),
            snapshot,
        },
        token,
    }
}

/// Mint a root capability and durably record its LINEAGE — the token stays in the return value.
///
/// The store never sees the secret: only [`AdmissionRecord::capability_hash`] crosses the
/// boundary, so audit.db is not a credential store and a lineage dump costs nothing.
///
/// Persist-then-hand-out is the ORDER that matters: a child holding a capability whose admission
/// never committed would run unattributable.
///
/// # Errors
/// [`AuditError::RunAlreadyExists`] when `workflow_run_id` is already admitted — the durable row
/// is left untouched and NO capability is issued; [`AuditError::EmptyAdmissionScope`] on a blank
/// `artifact_id` or `branch`, refused before any write; backend failures otherwise.
pub async fn mint_and_record_root(
    audit: &AuditDb,
    workflow_run_id: &str,
    definition_id: &str,
    artifact_id: &str,
    branch: &str,
    snapshot: i64,
    created_ms: i64,
) -> Result<MintedCapability, AuditError> {
    let minted = mint_root_admission(
        workflow_run_id,
        definition_id,
        artifact_id,
        branch,
        snapshot,
        created_ms,
    );
    audit.record_admission(&minted.record).await?;
    Ok(minted)
}

#[cfg(test)]
mod tests {
    use super::{MintedCapability, capability_hash, mint_and_record_root, mint_root_admission};
    use hylla_audit::{AdmissionLineage, AdmissionRecord, AuditDb};
    use tempfile::TempDir;

    async fn on_disk() -> (TempDir, AuditDb) {
        let dir = TempDir::new().expect("tempdir");
        let path = dir.path().join("audit.db");
        let db = AuditDb::open(path.to_str().expect("utf8 tempdir path"))
            .await
            .expect("open on-disk audit db");
        (dir, db)
    }

    /// Every column the admission INSERT writes, as its stored text. A spot check would pass a
    /// token parked in whichever column the checker forgot.
    fn all_eleven_columns(record: &AdmissionRecord) -> Vec<(&'static str, String)> {
        vec![
            ("workflow_run_id", record.workflow_run_id.clone()),
            ("root_workflow_run_id", record.root_workflow_run_id.clone()),
            (
                "parent_workflow_run_id",
                format!("{:?}", record.parent_workflow_run_id),
            ),
            (
                "parent_agent_run_id",
                format!("{:?}", record.parent_agent_run_id),
            ),
            ("depth", record.depth.to_string()),
            ("definition_ancestry", record.definition_ancestry.clone()),
            ("capability_hash", record.capability_hash.clone()),
            ("created_ms", record.created_ms.to_string()),
            ("artifact_id", record.artifact_id.clone()),
            ("branch", record.branch.clone()),
            ("snapshot", record.snapshot.to_string()),
        ]
    }

    async fn read_back(db: &AuditDb, minted: &MintedCapability) -> AdmissionRecord {
        match db
            .admission_by_capability_hash(&minted.record.capability_hash)
            .await
            .expect("lineage lookup")
        {
            AdmissionLineage::Unique(record) => record,
            other => panic!("expected a unique lineage, got {other:?}"),
        }
    }

    #[tokio::test]
    async fn mint_and_record_round_trips_by_capability_hash() {
        let (dir, db) = on_disk().await;
        let minted = mint_and_record_root(
            &db,
            "wf-run-disk-1",
            "def-a",
            "art-1",
            "feature/x",
            17,
            1_700_000_000_000,
        )
        .await
        .expect("mint and record");
        drop(db);

        let reopened = AuditDb::open(dir.path().join("audit.db").to_str().expect("utf8"))
            .await
            .expect("reopen");
        let stored = read_back(&reopened, &minted).await;
        assert_eq!(stored.workflow_run_id, "wf-run-disk-1");
        assert_eq!(stored.artifact_id, "art-1");
        assert_eq!(stored.branch, "feature/x");
        assert_eq!(stored.snapshot, 17);
        assert_eq!(stored, minted.record);
    }

    /// A blank scope is refused by the writer and NOTHING is issued — a token whose
    /// admission never committed would be a credential with no grant behind it.
    #[tokio::test]
    async fn mint_and_record_refuses_a_blank_scope_and_issues_nothing() {
        let (_dir, db) = on_disk().await;
        // `MintedCapability` holds the secret and deliberately has no `Debug`, so the
        // Ok arm is destructured rather than unwrapped.
        let err = match mint_and_record_root(&db, "wf-blank", "def-a", "art-1", "  ", 1, 0).await {
            Err(err) => err,
            Ok(_) => panic!("a blank branch is not a scope"),
        };
        assert!(
            matches!(err, hylla_audit::AuditError::EmptyAdmissionScope { ref column } if column == "branch"),
            "got {err:?}"
        );
        assert_eq!(
            db.admission_by_capability_hash(&capability_hash(b"unused"))
                .await
                .expect("lookup"),
            AdmissionLineage::Absent
        );
    }

    #[tokio::test]
    async fn mint_and_record_persists_no_column_containing_the_token() {
        let (_dir, db) = on_disk().await;
        let minted = mint_and_record_root(&db, "wf-run-disk-2", "def-a", "art-1", "main", 3, 42)
            .await
            .expect("mint and record");
        let stored = read_back(&db, &minted).await;
        for (column, value) in all_eleven_columns(&stored) {
            assert!(
                !value.contains(&minted.token),
                "{column} leaked the capability token"
            );
        }
        assert_eq!(
            stored.capability_hash,
            capability_hash(minted.token.as_bytes())
        );
    }

    #[tokio::test]
    async fn mint_and_record_twice_for_one_definition_yields_distinct_run_ids() {
        let (_dir, db) = on_disk().await;
        let first = mint_and_record_root(&db, "wf-run-disk-3a", "def-shared", "art", "main", 1, 1)
            .await
            .expect("first admission");
        let second = mint_and_record_root(&db, "wf-run-disk-3b", "def-shared", "art", "main", 1, 2)
            .await
            .expect("second admission");

        assert_ne!(first.record.workflow_run_id, second.record.workflow_run_id);
        assert_ne!(first.token, second.token);
        assert_eq!(
            read_back(&db, &first).await.workflow_run_id,
            "wf-run-disk-3a"
        );
        assert_eq!(
            read_back(&db, &second).await.workflow_run_id,
            "wf-run-disk-3b"
        );
    }

    const EMPTY_SHA256: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";
    const ABC_SHA256: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    /// FIPS 180-2 appendix B.2, the 448-bit two-block message. Transcribed, never computed here:
    /// an expectation derived from the function under test is not evidence about it.
    const FIPS_448_BIT_MESSAGE: &[u8] = b"abcdbcdecdefdefgefghfghighijhijkijkljklmklmnlmnomnopnopq";
    const FIPS_448_BIT_SHA256: &str =
        "248d6a61d20638b8e5c026930c3e6039a33ce45964ff2167f6ecedd419db06c1";

    #[test]
    fn capability_hash_matches_published_vectors() {
        assert_eq!(capability_hash(b""), EMPTY_SHA256);
        assert_eq!(capability_hash(b"abc"), ABC_SHA256);
        assert_eq!(capability_hash(FIPS_448_BIT_MESSAGE), FIPS_448_BIT_SHA256);
    }

    /// A prefix-only hash passes every other clause here. Only a suffix-sensitive one passes this.
    #[test]
    fn capability_hash_consumes_the_final_byte() {
        let mut left = vec![b'p'; 200];
        let mut right = left.clone();
        left.push(0x00);
        right.push(0x01);
        assert_eq!(left[..200], right[..200]);
        assert_ne!(capability_hash(&left), capability_hash(&right));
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
        let minted = mint_root_admission("wf-run-1", "def-a", "art", "main", 5, 1_700_000_000_000);
        assert_eq!(minted.record.root_workflow_run_id, "wf-run-1");
        assert_eq!(minted.record.workflow_run_id, "wf-run-1");
        assert_eq!(minted.record.parent_workflow_run_id, None);
        assert_eq!(minted.record.parent_agent_run_id, None);
        assert_eq!(minted.record.depth, 0);
        assert_eq!(minted.record.created_ms, 1_700_000_000_000);
        assert_eq!(minted.record.artifact_id, "art");
        assert_eq!(minted.record.branch, "main");
        assert_eq!(minted.record.snapshot, 5);
    }

    #[test]
    fn mint_root_admission_ancestry_round_trips_through_hostile_ids() {
        let hostile = r#"def-"a\b"#;
        let minted = mint_root_admission("wf-run-2", hostile, "art", "main", 1, 0);
        let ancestry: Vec<String> = serde_json::from_str(&minted.record.definition_ancestry)
            .expect("ancestry must be valid JSON");
        assert_eq!(ancestry, vec![hostile.to_string()]);
    }

    #[test]
    fn mint_root_admission_stores_the_hash_of_the_returned_token() {
        let minted = mint_root_admission("wf-run-3", "def-a", "art", "main", 1, 0);
        assert_eq!(
            minted.record.capability_hash,
            capability_hash(minted.token.as_bytes())
        );
    }

    #[test]
    fn mint_root_admission_token_is_not_the_run_id_and_never_repeats() {
        let first = mint_root_admission("wf-run-4", "def-a", "art", "main", 1, 0);
        let second = mint_root_admission("wf-run-4", "def-a", "art", "main", 1, 0);
        assert_ne!(first.token, "wf-run-4");
        assert_ne!(first.token, second.token);
        assert_ne!(first.record.capability_hash, second.record.capability_hash);
    }
}
