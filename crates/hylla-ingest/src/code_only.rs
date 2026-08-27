//! Code-only durable ingest wiring for hosts that intentionally disable the
//! document/blob pipeline.

use std::future::Future;
use std::sync::Arc;

use async_trait::async_trait;
use hylla_doc::{DocLoader, LoadedDoc};
use hylla_storage::{BlobStore, Storage, StorageError};
use thiserror::Error;

use crate::IngestPipeline;
use crate::embedding::ContentEmbeddingRuntime;

/// A document load reached the code-only pipeline despite its absent loader.
#[derive(Debug, Error)]
#[error("document loading is disabled for this code-only ingest pipeline")]
pub struct CodeOnlyDocLoadError;

/// Concrete loader type used only to satisfy the pipeline's generic type.
///
/// Code-only construction always passes `None`, so `Route::Doc` is reported as
/// `NoDocLoaderConfigured` and this implementation is unreachable. It remains
/// fail-loud if future wiring accidentally supplies it.
#[derive(Debug, Default)]
pub struct CodeOnlyDocLoader;

impl DocLoader for CodeOnlyDocLoader {
    type Error = CodeOnlyDocLoadError;

    fn load<B: BlobStore>(
        &self,
        bytes: Vec<u8>,
        blobs: &B,
    ) -> impl Future<Output = Result<LoadedDoc, Self::Error>> {
        let _ = (bytes, blobs);
        async { Err(CodeOnlyDocLoadError) }
    }
}

/// Blob implementation for a code-only pipeline.
///
/// No code route stores blobs. Every method fails loudly so an accidental
/// document/blob call can never masquerade as a successful no-op.
#[derive(Debug, Default)]
pub struct CodeOnlyBlobStore;

fn blob_disabled(operation: &'static str) -> StorageError {
    StorageError::Backend(Box::new(std::io::Error::other(format!(
        "blob operation {operation} is disabled for code-only ingest"
    ))))
}

#[async_trait]
impl BlobStore for CodeOnlyBlobStore {
    async fn put(
        &self,
        _bytes: &[u8],
        _content_type: &str,
    ) -> Result<hylla_model::BlobRef, StorageError> {
        Err(blob_disabled("put"))
    }

    async fn get(&self, _hash: &str) -> Result<Vec<u8>, StorageError> {
        Err(blob_disabled("get"))
    }

    async fn has(&self, _hash: &str) -> Result<bool, StorageError> {
        Err(blob_disabled("has"))
    }
}

/// Durable pipeline specialized for an already-shared storage trait object and
/// code-only routing.
pub type CodeOnlyIngestPipeline = IngestPipeline<dyn Storage, CodeOnlyDocLoader, CodeOnlyBlobStore>;

/// Builds a durable code-only pipeline over the host's shared storage handle.
///
/// `content_embedding` is a REQUIRED parameter, never a defaulted field: a
/// code-only host that forgets its declaration must be unable to express that
/// omission implicitly. `None` stays constructible because a zero-eligible
/// ingest is legitimately vector-less; an eligible-content ingest under `None`
/// is refused inside the pipeline before publication.
#[must_use]
pub fn code_only_pipeline(
    storage: Arc<dyn Storage>,
    content_embedding: Option<ContentEmbeddingRuntime>,
) -> CodeOnlyIngestPipeline {
    let pipeline = IngestPipeline::from_shared(storage, None, CodeOnlyBlobStore);
    match content_embedding {
        Some(runtime) => pipeline.with_content_embedding(runtime),
        None => pipeline,
    }
}
