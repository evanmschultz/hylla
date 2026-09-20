//! Versioned ingest-owned checkpoint receipt payloads.
//!
//! Storage persists these bytes opaquely. The seed contains every report fact
//! known before the atomic candidate transaction, while structural/vector
//! counters come only from the exact reports returned by that transaction.

use camino::Utf8PathBuf;
use hylla_model::ApplyReport;
use hylla_storage::{EmbeddingApplyReport, INGEST_RECEIPT_PAYLOAD_VERSION, ReconcileReport};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::report::{
    EmbeddingReceiptSeed, EmbeddingRuleProvenance, EmbeddingRunReportError, IngestReport,
    SkippedFile,
};
use crate::surfaces::lockfile::LockfileDependencyReport;

const SEED_KIND: &str = "ingest_report_seed";
const RESULT_KIND: &str = "ingest_report_result";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct ReceiptSeed {
    pub(crate) files_walked: u64,
    pub(crate) files_ingested: u64,
    pub(crate) files_skipped: u64,
    pub(crate) skipped: Vec<SkippedFile>,
    pub(crate) blobs_stored: u64,
    pub(crate) reconcile: ReconcileReport,
    pub(crate) ignored_project_configs: Vec<Utf8PathBuf>,
    pub(crate) lockfile_dependencies: Vec<LockfileDependencyReport>,
    pub(crate) embedding: EmbeddingReceiptSeed,
    #[serde(default)]
    pub(crate) embedding_rules: EmbeddingRuleProvenance,
}

#[derive(Serialize, Deserialize)]
struct Envelope<T> {
    version: u32,
    kind: String,
    payload: T,
}

#[derive(Debug, Error)]
pub(crate) enum CheckpointReceiptError {
    #[error("encode ingest checkpoint {payload} receipt: {source}")]
    Encode {
        payload: &'static str,
        #[source]
        source: serde_json::Error,
    },
    #[error("decode ingest checkpoint {payload} receipt: {source}")]
    Decode {
        payload: &'static str,
        #[source]
        source: serde_json::Error,
    },
    #[error(
        "unsupported ingest checkpoint {payload} receipt version {actual}; expected {expected}"
    )]
    UnsupportedVersion {
        payload: &'static str,
        expected: u32,
        actual: u32,
    },
    #[error("ingest checkpoint receipt kind mismatch: expected {expected}, observed {actual}")]
    Kind {
        expected: &'static str,
        actual: String,
    },
    #[error("construct finalized embedding report: {0}")]
    Embedding(#[from] EmbeddingRunReportError),
}

pub(crate) fn encode_seed(seed: &ReceiptSeed) -> Result<Vec<u8>, CheckpointReceiptError> {
    encode(SEED_KIND, "seed", seed)
}

pub(crate) fn decode_seed(bytes: &[u8]) -> Result<ReceiptSeed, CheckpointReceiptError> {
    decode(SEED_KIND, "seed", bytes)
}

pub(crate) fn assemble_report(
    seed: ReceiptSeed,
    applied: ApplyReport,
    embedding_applied: EmbeddingApplyReport,
) -> Result<IngestReport, CheckpointReceiptError> {
    Ok(IngestReport {
        files_walked: seed.files_walked,
        files_ingested: seed.files_ingested,
        files_skipped: seed.files_skipped,
        skipped: seed.skipped,
        nodes_written: applied.nodes_written,
        edges_written: applied.edges_written,
        blobs_stored: seed.blobs_stored,
        windows_closed: applied.windows_closed,
        reconcile: seed.reconcile,
        ignored_project_configs: seed.ignored_project_configs,
        lockfile_dependencies: seed.lockfile_dependencies,
        embedding: seed.embedding.finish(embedding_applied)?,
        embedding_rules: seed.embedding_rules,
    })
}

pub(crate) fn encode_result(report: &IngestReport) -> Result<Vec<u8>, CheckpointReceiptError> {
    encode(RESULT_KIND, "result", report)
}

pub(crate) fn decode_result(bytes: &[u8]) -> Result<IngestReport, CheckpointReceiptError> {
    decode(RESULT_KIND, "result", bytes)
}

fn encode<T: Serialize>(
    kind: &'static str,
    payload: &'static str,
    value: &T,
) -> Result<Vec<u8>, CheckpointReceiptError> {
    serde_json::to_vec(&Envelope {
        version: INGEST_RECEIPT_PAYLOAD_VERSION,
        kind: kind.to_owned(),
        payload: value,
    })
    .map_err(|source| CheckpointReceiptError::Encode { payload, source })
}

fn decode<T: for<'de> Deserialize<'de>>(
    expected_kind: &'static str,
    payload: &'static str,
    bytes: &[u8],
) -> Result<T, CheckpointReceiptError> {
    let envelope: Envelope<T> = serde_json::from_slice(bytes)
        .map_err(|source| CheckpointReceiptError::Decode { payload, source })?;
    if envelope.version != INGEST_RECEIPT_PAYLOAD_VERSION {
        return Err(CheckpointReceiptError::UnsupportedVersion {
            payload,
            expected: INGEST_RECEIPT_PAYLOAD_VERSION,
            actual: envelope.version,
        });
    }
    if envelope.kind != expected_kind {
        return Err(CheckpointReceiptError::Kind {
            expected: expected_kind,
            actual: envelope.kind,
        });
    }
    Ok(envelope.payload)
}
