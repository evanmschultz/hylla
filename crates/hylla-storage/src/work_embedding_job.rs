//! Durable admission identities, separate from embedding coverage and publication.

use thiserror::Error;

/// An opaque identity for a resolved, non-secret embedding declaration.
///
/// The caller supplies a canonical digest of all settings that affect the work,
/// excluding credential values. Storage must not resolve settings or persist secrets.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct WorkEmbeddingDeclarationId(String);

impl WorkEmbeddingDeclarationId {
    /// Accepts only a canonical 256-bit lowercase hexadecimal identity.
    ///
    /// # Errors
    /// Returns [`WorkEmbeddingDeclarationIdError`] for any other spelling.
    pub fn parse(value: impl Into<String>) -> Result<Self, WorkEmbeddingDeclarationIdError> {
        let value = value.into();
        if value.len() != 64
            || !value
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        {
            return Err(WorkEmbeddingDeclarationIdError);
        }
        Ok(Self(value))
    }

    /// The canonical, non-secret identity used for equality.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}

/// Does not echo rejected input, which might contain a credential.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
#[error("work embedding declaration identity must be 64 lowercase hexadecimal characters")]
pub struct WorkEmbeddingDeclarationIdError;

/// Admission is not evidence of vector coverage or worker execution.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkEmbeddingJobState {
    /// Durable intent only; no worker has been launched by admission.
    Pending,
}

/// A job identity belongs to the actual adapter store, not a caller's path label.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkEmbeddingJob {
    /// Persisted row UUID, shared by all admissions of the same coalescing key.
    pub uuid: String,
    /// Admission never declares embedding coverage ready.
    pub state: WorkEmbeddingJobState,
}

/// An ownership token is valid only while all four persisted fields still match.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkEmbeddingJobFence {
    pub job_uuid: String,
    pub owner_uuid: String,
    pub epoch: i64,
    pub lease_until_ms: i64,
}

/// Absolute caller-declared clock and lease boundary; storage chooses no duration.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkEmbeddingJobLease {
    pub now_ms: i64,
    pub lease_until_ms: i64,
}

impl WorkEmbeddingJobLease {
    /// Rejects negative clocks, empty leases and backwards expiry.
    pub fn validate(self) -> Result<(), WorkEmbeddingJobError> {
        validate_work_embedding_now(self.now_ms)?;
        if self.lease_until_ms <= self.now_ms {
            return Err(WorkEmbeddingJobError::InvalidLease);
        }
        Ok(())
    }
}

/// A canonical UUID prevents ambiguous owner and job spellings.
pub fn validate_work_embedding_uuid(value: &str) -> Result<(), WorkEmbeddingJobError> {
    if value.len() != 36
        || !value.bytes().enumerate().all(|(index, byte)| {
            if matches!(index, 8 | 13 | 18 | 23) {
                byte == b'-'
            } else {
                byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte)
            }
        })
        || value == "00000000-0000-0000-0000-000000000000"
    {
        return Err(WorkEmbeddingJobError::InvalidUuid);
    }
    Ok(())
}

/// The caller must supply a non-negative Unix millisecond clock.
pub fn validate_work_embedding_now(now_ms: i64) -> Result<(), WorkEmbeddingJobError> {
    if now_ms < 0 {
        return Err(WorkEmbeddingJobError::InvalidLease);
    }
    Ok(())
}

/// Provider-accepted outcomes are recoverable work, not published vector coverage.
#[derive(Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct WorkEmbeddingAcceptedBatch {
    pub job_uuid: String,
    pub attempt_uuid: String,
    pub writes: Vec<crate::EmbeddingWrite>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WorkEmbeddingResultState {
    Accepted,
    Published,
    CasRefused,
}

/// Exact node anchor for worker reconciliation, not public search readiness.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WorkEmbeddingCoverageKey {
    pub node_id: hylla_model::NodeId,
    pub facet: crate::EmbeddingFacet,
    pub snapshot_start: hylla_model::Snapshot,
    pub content_fingerprint: hylla_model::HashHex,
}

/// Internal recovery data; this payload must not be exposed by public status tools.
#[derive(Clone, PartialEq)]
pub struct WorkEmbeddingJobResult {
    pub uuid: String,
    pub batch: WorkEmbeddingAcceptedBatch,
    pub state: WorkEmbeddingResultState,
}

#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum WorkEmbeddingJobError {
    #[error("work embedding job and owner identities must be canonical non-nil UUIDs")]
    InvalidUuid,
    #[error("work embedding lease requires non-negative now and an expiry strictly after now")]
    InvalidLease,
    #[error("work embedding job was not admitted")]
    NotFound,
    #[error("work embedding job has an active competing owner")]
    OwnerActive,
    #[error("work embedding ownership token is stale or expired")]
    StaleFence,
    #[error("work embedding fence epoch cannot advance")]
    EpochExhausted,
    #[error("work embedding result belongs to a different job")]
    CrossJob,
    #[error("work embedding attempt already has a different accepted payload")]
    AttemptConflict,
    #[error("work embedding accepted batch must not be empty")]
    EmptyBatch,
    #[error("work embedding accepted result is malformed")]
    InvalidResult,
    #[error("work embedding publication scope or captured declaration differs from admission")]
    AdmissionMismatch,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn declaration_identity_preserves_each_accepted_canonical_spelling() {
        for value in ["0".repeat(64), "a".repeat(64), "0123456789abcdef".repeat(4)] {
            let identity = WorkEmbeddingDeclarationId::parse(value.clone()).unwrap();
            assert_eq!(identity.as_str(), value);
        }
    }

    #[test]
    fn declaration_identity_rejects_length_and_alphabet_independently() {
        for value in ["a".repeat(63), "a".repeat(65), String::new()] {
            assert!(WorkEmbeddingDeclarationId::parse(value).is_err());
        }
        for invalid in ['g', 'A', '-', ' ', 'é'] {
            for index in [0, 31, 63] {
                let mut value = "a".repeat(64);
                value.replace_range(index..=index, &invalid.to_string());
                let error = WorkEmbeddingDeclarationId::parse(value.clone()).unwrap_err();
                assert!(!error.to_string().contains(&value));
            }
        }
    }
}
