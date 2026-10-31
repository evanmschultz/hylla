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
