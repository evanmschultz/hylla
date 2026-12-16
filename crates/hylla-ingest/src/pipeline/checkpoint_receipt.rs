//! Versioned ingest-owned checkpoint receipt payloads.
//!
//! Storage persists these bytes opaquely. The seed contains every report fact
//! known before the atomic candidate transaction, while structural/vector
//! counters come only from the exact reports returned by that transaction.

use hylla_model::ApplyReport;
use hylla_storage::{EmbeddingApplyReport, INGEST_RECEIPT_PAYLOAD_VERSION, ReconcileReport};
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::lsp::imports::UnresolvedImport;
use crate::report::{
    CallHierarchyGap, ContentSplitReport, DeclaredBodyGap, DocLinkReport, EmbeddingReceiptSeed,
    EmbeddingRuleProvenance, EmbeddingRunReportError, ImplementsGap, IngestReport, ReExportGap,
    ServerWithoutReadySignal, SkippedFile, UnchangedReport, UnservedLanguage,
};
use crate::skiplist::SkipListReport;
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
    /// Defaulted: a receipt written before this field existed carries an
    /// interrupted run's only record of its work, and a resume that refused to
    /// decode it would turn a recoverable crash into a lost one. Empty is what
    /// the binary that wrote it reported.
    #[serde(default)]
    pub(crate) unserved_languages: Vec<UnservedLanguage>,
    /// Defaulted for the same reason as `unserved_languages`.
    #[serde(default)]
    pub(crate) servers_without_ready_signal: Vec<ServerWithoutReadySignal>,
    /// Defaulted for the same reason as `unserved_languages`.
    #[serde(default)]
    pub(crate) implements_gaps: Vec<ImplementsGap>,
    /// Defaulted for the same reason as `unserved_languages`.
    #[serde(default)]
    pub(crate) declared_body_gaps: Vec<DeclaredBodyGap>,
    /// Defaulted for the same reason as `unserved_languages`.
    #[serde(default)]
    pub(crate) call_hierarchy_gaps: Vec<CallHierarchyGap>,
    /// Defaulted for the same reason as `unserved_languages`.
    #[serde(default)]
    pub(crate) re_export_gaps: Vec<ReExportGap>,
    pub(crate) lockfile_dependencies: Vec<LockfileDependencyReport>,
    /// Defaulted for the same reason as `unserved_languages`.
    #[serde(default)]
    pub(crate) skip_list: SkipListReport,
    pub(crate) embedding: EmbeddingReceiptSeed,
    #[serde(default)]
    pub(crate) embedding_rules: EmbeddingRuleProvenance,
    #[serde(default)]
    pub(crate) content_splits: ContentSplitReport,
    /// Summary-facet vectors the candidate transaction writes beside content
    /// ones; the embedding report partitions CONTENT inputs, so these leave
    /// the applied count before it is checked. Defaulted: older receipts wrote
    /// none.
    #[serde(default)]
    pub(crate) carried_summary_vectors: u64,
    /// Defaulted for the same reason as `unserved_languages`.
    #[serde(default)]
    pub(crate) unresolved_imports: Vec<UnresolvedImport>,
    /// Defaulted for the same reason as `unserved_languages`: a binary that
    /// predates it rewrote every row, so it kept none.
    #[serde(default)]
    pub(crate) unchanged: UnchangedReport,
    /// Defaulted for the same reason as `unserved_languages`: a binary that
    /// predates it read no link.
    #[serde(default)]
    pub(crate) doc_links: DocLinkReport,
    /// What this ingest's vectors were made under. Defaulted to unrecorded,
    /// which the next ingest reads as "unknown" and so keeps no row.
    #[serde(default)]
    pub(crate) embedding_declaration: EmbeddingDeclaration,
    /// The base's declaration this ingest compared its own against before
    /// keeping any row, so a retry of this candidate decides the same way.
    /// `None` when the base's was unknown and nothing was kept.
    #[serde(default)]
    pub(crate) kept_against: Option<Declaration>,
}

/// The embedding model a graph's vectors were made with.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub(crate) enum EmbeddingDeclaration {
    /// Written by a binary that recorded none.
    #[default]
    Unrecorded,
    /// No vector was made.
    Vectorless,
    /// Every vector came from this model at this width.
    Model {
        /// The declared model id.
        model: String,
        /// The declared vector width.
        dimension: u32,
    },
}

/// Everything that decides which vectors a node carries: the model, and the
/// per-language rule that says what of each node is embedded.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct Declaration {
    pub(crate) embedding: EmbeddingDeclaration,
    pub(crate) rules: EmbeddingRuleProvenance,
}

impl Declaration {
    /// Whether a row kept from a graph made under `self` carries exactly the
    /// vectors `now` would give it. A language either side did not walk has
    /// no node the other kept, so only the languages both walked compare.
    pub(crate) fn keeps_vectors_under(&self, now: &Declaration) -> bool {
        if self.embedding == EmbeddingDeclaration::Unrecorded || self.embedding != now.embedding {
            return false;
        }
        match (&self.rules, &now.rules) {
            (EmbeddingRuleProvenance::Undeclared, EmbeddingRuleProvenance::Undeclared) => true,
            (
                EmbeddingRuleProvenance::Declared { languages: before },
                EmbeddingRuleProvenance::Declared { languages: after },
            ) => before.iter().all(|rule| {
                after
                    .iter()
                    .find(|other| other.language == rule.language)
                    .is_none_or(|other| other == rule)
            }),
            _ => false,
        }
    }
}

impl ReceiptSeed {
    /// The declaration this seed's ingest ran under.
    pub(crate) fn declaration(&self) -> Declaration {
        Declaration {
            embedding: self.embedding_declaration.clone(),
            rules: self.embedding_rules.clone(),
        }
    }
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
    let content_applied = EmbeddingApplyReport {
        embedded: embedding_applied
            .embedded
            .checked_sub(seed.carried_summary_vectors)
            .ok_or(EmbeddingRunReportError::NumericOverflow {
                field: "carried_summary_vectors",
            })?,
        ..embedding_applied
    };
    Ok(IngestReport {
        request_trace_path: None,
        files_walked: seed.files_walked,
        files_ingested: seed.files_ingested,
        files_skipped: seed.files_skipped,
        skipped: seed.skipped,
        nodes_written: applied.nodes_written,
        edges_written: applied.edges_written,
        blobs_stored: seed.blobs_stored,
        windows_closed: applied.windows_closed,
        reconcile: seed.reconcile,
        unserved_languages: seed.unserved_languages,
        servers_without_ready_signal: seed.servers_without_ready_signal,
        implements_gaps: seed.implements_gaps,
        declared_body_gaps: seed.declared_body_gaps,
        call_hierarchy_gaps: seed.call_hierarchy_gaps,
        re_export_gaps: seed.re_export_gaps,
        lockfile_dependencies: seed.lockfile_dependencies,
        skip_list: seed.skip_list,
        embedding: seed.embedding.finish(content_applied)?,
        embedding_rules: seed.embedding_rules,
        content_splits: seed.content_splits,
        carried_summary_vectors: seed.carried_summary_vectors,
        unresolved_imports: seed.unresolved_imports,
        unchanged: seed.unchanged,
        doc_links: seed.doc_links,
        // The pipeline sets these from the call itself; a receipt holds neither.
        ignore_patterns: Vec::new(),
        files_ignored_by_call: 0,
        not_read: crate::not_read::NotRead::default(),
        plain_text: None,
        structural_only: None,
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

#[cfg(test)]
mod tests {
    use super::*;

    /// A seed written by a binary that knew nothing of `unserved_languages`
    /// still resumes: the version gate passes it, so a decode that demanded the
    /// field would fail a crash recovery this field has no bearing on.
    #[test]
    fn a_seed_written_before_the_field_existed_still_decodes() {
        let bytes = serde_json::to_vec(&serde_json::json!({
            "version": INGEST_RECEIPT_PAYLOAD_VERSION,
            "kind": SEED_KIND,
            "payload": {
                "files_walked": 3,
                "files_ingested": 3,
                "files_skipped": 0,
                "skipped": [],
                "blobs_stored": 0,
                "reconcile": ReconcileReport::default(),
                "ignored_project_configs": ["pkg/tsconfig.json"],
                "lockfile_dependencies": [],
                "embedding": EmbeddingReceiptSeed::vectorless(0),
            }
        }))
        .expect("encode a prior-shape seed");

        let seed = decode_seed(&bytes).expect("a prior-shape seed decodes");
        assert_eq!(seed.files_ingested, 3);
        assert!(
            seed.unserved_languages.is_empty(),
            "the binary that wrote it reported none: {seed:?}"
        );
        assert!(seed.servers_without_ready_signal.is_empty(), "{seed:?}");
        assert!(seed.implements_gaps.is_empty(), "{seed:?}");
        assert!(seed.declared_body_gaps.is_empty(), "{seed:?}");
        assert!(seed.re_export_gaps.is_empty(), "{seed:?}");
        assert_eq!(seed.carried_summary_vectors, 0);
        assert!(seed.unresolved_imports.is_empty(), "{seed:?}");
        assert_eq!(seed.unchanged, UnchangedReport::default());
        assert_eq!(seed.doc_links, DocLinkReport::default());
    }

    /// A resumed ingest reports the same `implements` gap the interrupted one
    /// found: the seed is the only place that fact survives the crash.
    #[test]
    fn an_implements_gap_survives_the_checkpoint_into_the_report() {
        let gap = ImplementsGap {
            language: "go".into(),
            reason: crate::report::ImplementsGapReason::NothingDeclaredImplementable,
        };
        let seed = ReceiptSeed {
            implements_gaps: vec![gap.clone()],
            ..seed_carrying(0)
        };
        let decoded = decode_seed(&encode_seed(&seed).expect("encode")).expect("decode");
        let report =
            assemble_report(decoded, ApplyReport::default(), applied(0)).expect("assemble");
        assert_eq!(report.implements_gaps, [gap]);
    }

    /// A resumed ingest names the same server without a ready signal the
    /// interrupted one queried: the resume asks no server, so the seed is the
    /// only place that fact survives the crash.
    #[test]
    fn a_server_without_a_ready_signal_survives_the_checkpoint_into_the_report() {
        let server = ServerWithoutReadySignal {
            language: "python".into(),
            command: "pyright-langserver".into(),
        };
        let seed = ReceiptSeed {
            servers_without_ready_signal: vec![server.clone()],
            ..seed_carrying(0)
        };
        let decoded = decode_seed(&encode_seed(&seed).expect("encode")).expect("decode");
        let report =
            assemble_report(decoded, ApplyReport::default(), applied(0)).expect("assemble");
        assert_eq!(report.servers_without_ready_signal, [server]);
    }

    /// A resumed ingest names the same body-less declaration the interrupted
    /// one could not link to its body.
    #[test]
    fn a_declared_body_gap_survives_the_checkpoint_into_the_report() {
        let gap = DeclaredBodyGap {
            node_id: "example/foo@main::src/lib.rs/report".into(),
            reason: crate::report::DeclaredBodyGapReason::ServerPlacedNowhere,
        };
        let seed = ReceiptSeed {
            declared_body_gaps: vec![gap.clone()],
            ..seed_carrying(0)
        };
        let decoded = decode_seed(&encode_seed(&seed).expect("encode")).expect("decode");
        let report =
            assemble_report(decoded, ApplyReport::default(), applied(0)).expect("assemble");
        assert_eq!(report.declared_body_gaps, [gap]);
    }

    /// A resumed ingest names the same re-export the interrupted one could
    /// not link to what it exposes.
    #[test]
    fn a_re_export_gap_survives_the_checkpoint_into_the_report() {
        let gap = ReExportGap {
            node_id: "example/foo@main::src/lib.rs".into(),
            path: "src/lib.rs".into(),
            line: 2,
            name: Some("Thing".into()),
            reason: crate::report::ReExportGapReason::ServerPlacedNowhere,
        };
        let seed = ReceiptSeed {
            re_export_gaps: vec![gap.clone()],
            ..seed_carrying(0)
        };
        let decoded = decode_seed(&encode_seed(&seed).expect("encode")).expect("decode");
        let report =
            assemble_report(decoded, ApplyReport::default(), applied(0)).expect("assemble");
        assert_eq!(report.re_export_gaps, [gap]);
    }

    fn seed_carrying(carried_summary_vectors: u64) -> ReceiptSeed {
        ReceiptSeed {
            files_walked: 0,
            files_ingested: 0,
            files_skipped: 0,
            skipped: Vec::new(),
            blobs_stored: 0,
            reconcile: ReconcileReport::default(),
            unserved_languages: Vec::new(),
            servers_without_ready_signal: Vec::new(),
            implements_gaps: Vec::new(),
            declared_body_gaps: Vec::new(),
            call_hierarchy_gaps: Vec::new(),
            re_export_gaps: Vec::new(),
            lockfile_dependencies: Vec::new(),
            skip_list: SkipListReport::default(),
            embedding: EmbeddingReceiptSeed::vectorless(0),
            embedding_rules: EmbeddingRuleProvenance::default(),
            content_splits: ContentSplitReport::default(),
            carried_summary_vectors,
            unresolved_imports: Vec::new(),
            unchanged: UnchangedReport::default(),
            doc_links: DocLinkReport::default(),
            embedding_declaration: EmbeddingDeclaration::default(),
            kept_against: None,
        }
    }

    fn rule(language: &str, units: &[&str]) -> crate::report::LanguageEmbeddingRule {
        crate::report::LanguageEmbeddingRule {
            language: language.into(),
            content_embedded_kinds: units.iter().map(|k| (*k).to_owned()).collect(),
            summary_only_kinds: Vec::new(),
            graph_only_kinds: Vec::new(),
        }
    }

    fn declared(model: &str, rules: Vec<crate::report::LanguageEmbeddingRule>) -> Declaration {
        Declaration {
            embedding: EmbeddingDeclaration::Model {
                model: model.into(),
                dimension: 2,
            },
            rules: EmbeddingRuleProvenance::Declared { languages: rules },
        }
    }

    /// A kept row's vectors are right only under the model and the rules that
    /// made them: another model, another width, another rule for a language
    /// both walked, or a base that recorded nothing, keeps no row; a language
    /// only one side walked does not count.
    #[test]
    fn only_the_same_model_and_rules_keep_vectors() {
        let base = declared("m", vec![rule("rust", &["function_item"])]);
        assert!(base.keeps_vectors_under(&base));
        assert!(
            !base.keeps_vectors_under(&declared("other", vec![rule("rust", &["function_item"])]))
        );
        let mut wider = base.clone();
        wider.embedding = EmbeddingDeclaration::Model {
            model: "m".into(),
            dimension: 3,
        };
        assert!(!base.keeps_vectors_under(&wider));
        assert!(!base.keeps_vectors_under(&declared("m", vec![rule("rust", &[])])));
        assert!(base.keeps_vectors_under(&declared(
            "m",
            vec![rule("python", &[]), rule("rust", &["function_item"])]
        )));
        let mut unrecorded = base.clone();
        unrecorded.embedding = EmbeddingDeclaration::Unrecorded;
        assert!(!unrecorded.keeps_vectors_under(&unrecorded));
        let mut undeclared = base.clone();
        undeclared.rules = EmbeddingRuleProvenance::Undeclared;
        assert!(!undeclared.keeps_vectors_under(&base));
    }

    /// A seed a binary wrote before the declaration was recorded decodes as
    /// unrecorded, which keeps nothing.
    #[test]
    fn a_seed_without_a_declaration_decodes_as_unrecorded() {
        let mut json: serde_json::Value =
            serde_json::from_slice(&encode_seed(&seed_carrying(0)).expect("encode")).expect("json");
        let payload = json["payload"].as_object_mut().expect("payload");
        payload.remove("embedding_declaration");
        payload.remove("kept_against");
        let decoded = decode_seed(&serde_json::to_vec(&json).expect("bytes")).expect("decode");
        assert_eq!(
            decoded.embedding_declaration,
            EmbeddingDeclaration::Unrecorded
        );
        assert_eq!(decoded.kept_against, None);
    }

    /// A resumed ingest names the same unresolved imports, the same kept rows
    /// and the same link counts the interrupted one found: the resume asks no server and reads no
    /// prior graph, so the seed is the only place either survives the crash.
    #[test]
    fn unresolved_imports_and_kept_rows_survive_the_checkpoint_into_the_report() {
        let unresolved = UnresolvedImport {
            path: "web/counter.tsx".into(),
            line: 1,
            name: "useState".into(),
            language: "tsx".into(),
            reason: Some("The language server did not answer before the deadline.".into()),
        };
        let unchanged = UnchangedReport {
            files: 3,
            nodes: 40,
            edges: 70,
        };
        let doc_links = DocLinkReport {
            outside_artifact: 1,
            with_scheme: 2,
            self_links: 3,
            anchor_misses: 4,
        };
        let seed = ReceiptSeed {
            unresolved_imports: vec![unresolved.clone()],
            unchanged,
            doc_links,
            ..seed_carrying(0)
        };
        let decoded = decode_seed(&encode_seed(&seed).expect("encode")).expect("decode");
        let report =
            assemble_report(decoded, ApplyReport::default(), applied(0)).expect("assemble");
        assert_eq!(report.unresolved_imports, [unresolved]);
        assert_eq!(report.unchanged, unchanged);
        assert_eq!(report.doc_links, doc_links);
    }

    fn applied(embedded: u64) -> EmbeddingApplyReport {
        EmbeddingApplyReport {
            embedded,
            rejected_over_cap: 0,
        }
    }

    #[test]
    fn carried_summary_vectors_leave_the_content_count() {
        let report = assemble_report(seed_carrying(2), ApplyReport::default(), applied(2))
            .expect("two summary vectors and no content input partition exactly");
        assert_eq!(report.carried_summary_vectors, 2, "the report shows them");
    }

    #[test]
    fn more_carried_summary_vectors_than_applied_refuse() {
        let error = assemble_report(seed_carrying(2), ApplyReport::default(), applied(1))
            .expect_err("a transaction cannot have written fewer vectors than it was handed");
        assert!(
            matches!(
                error,
                CheckpointReceiptError::Embedding(EmbeddingRunReportError::NumericOverflow {
                    field: "carried_summary_vectors"
                })
            ),
            "{error:?}"
        );
    }
}
