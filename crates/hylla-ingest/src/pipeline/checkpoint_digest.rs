//! Canonical, versioned identities for durable ingest checkpoint transitions.
//!
//! The binary preimages below are injectively framed over Hylla's canonical
//! persisted-value domain. SHA-256 then supplies the collision-resistant
//! compact identity stored by the checkpoint port. The encoding deliberately
//! does not depend on serde, `Debug`, `Display`, enum discriminants, platform
//! integer widths, or filesystem path normalization.

use std::cmp::Ordering;
use std::collections::BTreeSet;

use hylla_model::{
    ArtifactRef, ChangeSet, ConfidenceTier, Edge, EdgeFamily, EmbeddingIneligibleReason,
    Enrichment, EnrichmentStatus, ExternalCall, HashHex, Locator, Node, NodeCore, NodeId, Scope,
    Snapshot, SnapshotWindow,
};
use hylla_storage::{
    EmbeddingFacet, EmbeddingOutcome, EmbeddingWrite, IngestDigest, SnapshotVersion,
};
use sha2::{Digest, Sha256};
use thiserror::Error;

use crate::embedding::{ContentEmbeddingRuntime, ContentFallback, PreparedEmbeddingBatch};

const REQUEST_DOMAIN: &[u8] = b"hylla.ingest.request";
const WRITE_DOMAIN: &[u8] = b"hylla.ingest.write";
const PUBLICATION_MAPPING_DOMAIN: &[u8] = b"hylla.ingest.publication-mapping";
const DIGEST_SCHEMA_VERSION: u32 = 11;
const PUBLICATION_MAPPING_SCHEMA_VERSION: u32 = 1;

/// Complete pre-provider identity of one logical ingest request.
pub(crate) struct RequestDigestInput<'a> {
    pub(crate) artifact: &'a ArtifactRef,
    pub(crate) expected_base: Option<Snapshot>,
    pub(crate) candidate: Snapshot,
    pub(crate) publication_mapping: Option<&'a SnapshotVersion>,
    pub(crate) changes: &'a ChangeSet,
    pub(crate) retained_nodes: &'a [hylla_storage::RetainedCandidateNode],
    pub(crate) geometry_effects: &'a [hylla_storage::CandidatePlacementEffect],
    pub(crate) authoritative_outbound_sources: &'a [hylla_storage::CandidateGenerationGuard],
    pub(crate) retained_summary_invalidations: &'a [hylla_storage::RetainedSummaryInvalidation],
    pub(crate) embedding: EmbeddingRequest<'a>,
}

/// Provider-independent embedding request state.
pub(crate) enum EmbeddingRequest<'a> {
    /// No vector capability was selected.
    Vectorless { nodes_seen: usize },
    /// Exact runtime configuration and prepared provider inputs.
    Configured {
        runtime: &'a ContentEmbeddingRuntime,
        prepared: &'a PreparedEmbeddingBatch,
    },
}

/// A value could not be represented in the canonical checkpoint domain.
#[derive(Debug, Error, PartialEq, Eq)]
pub(crate) enum CanonicalDigestError {
    #[error("duplicate node identity in canonical changeset: {node_id}")]
    DuplicateNode { node_id: NodeId },
    #[error("duplicate edge identity in canonical changeset: {from} -> {to}")]
    DuplicateEdge { from: NodeId, to: NodeId },
    #[error("duplicate embedding identity in canonical set: {node_id}")]
    DuplicateEmbedding { node_id: NodeId },
    #[error("prepared embedding inputs are not in strict NodeId order at {node_id}")]
    PreparedInputOrder { node_id: NodeId },
    #[error("duplicate prepared embedding identity across outcome partitions: {node_id}")]
    DuplicatePreparedIdentity { node_id: NodeId },
    #[error(
        "prepared embedding partition mismatch: nodes_seen={nodes_seen}, eligible={eligible_count}, prepared={prepared_count}, invalid_utf8={invalid_utf8}, ineligible={ineligible}"
    )]
    PreparedPartition {
        nodes_seen: usize,
        eligible_count: usize,
        prepared_count: usize,
        invalid_utf8: usize,
        ineligible: usize,
    },
    #[error("embedding runtime dimension {runtime} differs from prepared dimension {prepared}")]
    RuntimeDimension { runtime: u32, prepared: u32 },
    #[error("embedding prepared scope differs from changeset scope")]
    PreparedScope,
    #[error("value for {field} does not fit canonical u64")]
    IntegerWidth { field: &'static str },
    #[error("non-finite f32 in {field} (bits 0x{bits:08x})")]
    NonFiniteFloat { field: &'static str, bits: u32 },
}

/// Hash the exact logical request before any provider outcome exists.
pub(crate) fn request_digest(
    input: RequestDigestInput<'_>,
) -> Result<IngestDigest, CanonicalDigestError> {
    let mut encoder = CanonicalEncoder::new(REQUEST_DOMAIN);
    encode_artifact(&mut encoder, input.artifact);
    encode_option(&mut encoder, input.expected_base.as_ref(), encode_snapshot);
    encode_snapshot(&mut encoder, &input.candidate);
    encode_publication_mapping(&mut encoder, input.publication_mapping);
    encode_changeset(&mut encoder, input.changes)?;
    let mut retained: Vec<_> = input.retained_nodes.iter().collect();
    retained.sort_by(|a, b| a.generation.node_id.cmp(&b.generation.node_id));
    encoder.count(retained.len(), "retained candidate nodes")?;
    let mut seen = BTreeSet::new();
    for keep in retained {
        if !seen.insert(&keep.generation.node_id) {
            return Err(CanonicalDigestError::DuplicateNode {
                node_id: keep.generation.node_id.clone(),
            });
        }
        encode_generation_guard(&mut encoder, &keep.generation);
        encoder.string(keep.file_path.as_str());
        encoder.string(keep.expected_own_content.as_hash().as_str());
    }
    let mut sources: Vec<_> = input.authoritative_outbound_sources.iter().collect();
    sources.sort_by(|a, b| a.node_id.cmp(&b.node_id));
    encoder.count(sources.len(), "authoritative outbound sources")?;
    let mut seen = BTreeSet::new();
    for guard in sources {
        if !seen.insert(&guard.node_id) {
            return Err(CanonicalDigestError::DuplicateNode {
                node_id: guard.node_id.clone(),
            });
        }
        encode_generation_guard(&mut encoder, guard);
    }
    let mut invalidations: Vec<_> = input.retained_summary_invalidations.iter().collect();
    invalidations.sort_by(|a, b| a.node_id.cmp(&b.node_id));
    encoder.count(invalidations.len(), "retained summary invalidations")?;
    for invalidation in invalidations {
        encoder.bytes(invalidation.node_id.as_str().as_bytes());
        encoder.bytes(invalidation.expected_uuid.as_bytes());
        encode_snapshot(&mut encoder, &invalidation.expected_version_start);
        encoder.bytes(
            invalidation
                .expected_content_fingerprint
                .as_str()
                .as_bytes(),
        );
    }
    let mut effects: Vec<_> = input.geometry_effects.iter().collect();
    effects.sort_by(|a, b| a.target.node_id().cmp(b.target.node_id()));
    encoder.count(effects.len(), "geometry effects")?;
    let mut seen = BTreeSet::new();
    for effect in effects {
        if !seen.insert(effect.target.node_id()) {
            return Err(CanonicalDigestError::DuplicateNode {
                node_id: effect.target.node_id().clone(),
            });
        }
        match &effect.target {
            hylla_storage::CandidatePlacementTarget::CandidateNew(id) => {
                encoder.u8(0);
                encoder.string(id.as_str());
            }
            hylla_storage::CandidatePlacementTarget::Existing(guard) => {
                encoder.u8(1);
                encode_generation_guard(&mut encoder, guard);
            }
        }
        encoder.bool(effect.expected.is_some());
        if let Some(old) = &effect.expected {
            encoder.string(old.uuid.as_str());
            encoder.string(old.node_id.as_str());
            encoder.string(old.placement.geometry.content_generation.as_str());
            let g = &old.placement.geometry;
            encode_geometry_coordinates(
                &mut encoder,
                g.file_path.as_str(),
                g.start_byte,
                g.end_byte,
                g.start_line,
                g.start_col,
                g.end_line,
                g.end_col,
            );
            encode_placement_window(&mut encoder, old.placement.valid_during);
        }
        let g = &effect.coordinates;
        encode_geometry_coordinates(
            &mut encoder,
            &g.file_path,
            g.start_byte,
            g.end_byte,
            g.start_line,
            g.start_col,
            g.end_line,
            g.end_col,
        );
        encode_placement_window(&mut encoder, effect.valid_during);
    }
    encode_embedding_request(&mut encoder, input.changes, input.embedding)?;
    Ok(encoder.finish())
}

/// Hash the exact first winning provider outcomes and receipt seed.
///
/// This is an audit identity, not a retry/conflict key: nondeterministic
/// providers may produce different write digests for one request digest.
pub(crate) fn write_digest(
    request: &IngestDigest,
    writes: &[EmbeddingWrite],
    payload_version: u32,
    receipt_seed: &[u8],
) -> Result<IngestDigest, CanonicalDigestError> {
    let mut encoder = CanonicalEncoder::new(WRITE_DOMAIN);
    encoder.bytes(request.as_str().as_bytes());

    let mut ordered: Vec<&EmbeddingWrite> = writes.iter().collect();
    ordered.sort_by(|left, right| {
        node_id_cmp(&left.node_id, &right.node_id).then(left.facet.cmp(&right.facet))
    });
    reject_duplicate_writes(&ordered)?;
    encoder.count(ordered.len(), "embedding writes")?;
    for write in ordered {
        encode_embedding_write(&mut encoder, write)?;
    }

    encoder.u32(payload_version);
    encoder.bytes(receipt_seed);
    Ok(encoder.finish())
}

fn encode_placement_window(encoder: &mut CanonicalEncoder, window: hylla_model::PlacementWindow) {
    // An axis tag prevents future bounds from aliasing the snapshot clock.
    match window.axis() {
        hylla_model::PlacementAxis::Snapshot => encoder.u8(0),
        _ => unreachable!("unsupported placement axis"),
    }
    let window = window.as_snapshot();
    encoder.i64(window.version_start.value());
    encoder.bool(window.version_end.is_some());
    if let Some(end) = window.version_end {
        encoder.i64(end.value());
    }
}

fn encode_geometry_coordinates(
    encoder: &mut CanonicalEncoder,
    path: &str,
    start: u64,
    end: u64,
    start_line: u32,
    start_col: u32,
    end_line: u32,
    end_col: u32,
) {
    encoder.string(path);
    encoder.u64(start);
    encoder.u64(end);
    encoder.u32(start_line);
    encoder.u32(start_col);
    encoder.u32(end_line);
    encoder.u32(end_col);
}

struct CanonicalEncoder(Sha256);

impl CanonicalEncoder {
    fn new(domain: &[u8]) -> Self {
        let mut this = Self(Sha256::new());
        this.bytes(domain);
        this.u32(DIGEST_SCHEMA_VERSION);
        this
    }

    fn raw(&mut self, bytes: &[u8]) {
        self.0.update(bytes);
    }

    fn bytes(&mut self, bytes: &[u8]) {
        self.u64(u64::try_from(bytes.len()).expect("byte slice length fits u64"));
        self.raw(bytes);
    }

    fn string(&mut self, value: &str) {
        self.bytes(value.as_bytes());
    }

    fn count(&mut self, value: usize, field: &'static str) -> Result<(), CanonicalDigestError> {
        self.u64(u64::try_from(value).map_err(|_| CanonicalDigestError::IntegerWidth { field })?);
        Ok(())
    }

    fn bool(&mut self, value: bool) {
        self.u8(u8::from(value));
    }

    fn u8(&mut self, value: u8) {
        self.raw(&[value]);
    }

    fn i8(&mut self, value: i8) {
        self.raw(&value.to_le_bytes());
    }

    fn u16(&mut self, value: u16) {
        self.raw(&value.to_le_bytes());
    }

    fn u32(&mut self, value: u32) {
        self.raw(&value.to_le_bytes());
    }

    fn i32(&mut self, value: i32) {
        self.raw(&value.to_le_bytes());
    }

    fn u64(&mut self, value: u64) {
        self.raw(&value.to_le_bytes());
    }

    fn i64(&mut self, value: i64) {
        self.raw(&value.to_le_bytes());
    }

    fn finish(self) -> IngestDigest {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let digest = self.0.finalize();
        let mut encoded = String::with_capacity(64);
        for byte in digest {
            encoded.push(char::from(HEX[usize::from(byte >> 4)]));
            encoded.push(char::from(HEX[usize::from(byte & 0x0f)]));
        }
        IngestDigest::new(encoded).expect("SHA-256 lowercase hex is a valid ingest digest")
    }
}

fn encode_generation_guard(
    encoder: &mut CanonicalEncoder,
    guard: &hylla_storage::CandidateGenerationGuard,
) {
    encoder.string(guard.node_id.as_str());
    encoder.string(&guard.expected_uuid);
    encode_snapshot(encoder, &guard.expected_version_start);
}

fn encode_changeset(
    encoder: &mut CanonicalEncoder,
    changes: &ChangeSet,
) -> Result<(), CanonicalDigestError> {
    let ChangeSet {
        scope,
        evict_file_paths,
        nodes,
        edges,
    } = changes;
    encode_scope(encoder, scope);

    let mut paths: Vec<&str> = evict_file_paths.iter().map(|path| path.as_str()).collect();
    paths.sort_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
    encoder.count(paths.len(), "evict paths")?;
    for path in paths {
        encoder.string(path);
    }

    let mut nodes: Vec<&Node> = nodes.iter().collect();
    nodes.sort_by(|left, right| node_id_cmp(&left.core.id, &right.core.id));
    reject_duplicate_nodes(&nodes)?;
    encoder.count(nodes.len(), "nodes")?;
    for node in nodes {
        encode_node(encoder, node)?;
    }

    let mut edges: Vec<&Edge> = edges.iter().collect();
    edges.sort_by(|left, right| edge_identity_cmp(left, right));
    reject_duplicate_edges(&edges)?;
    encoder.count(edges.len(), "edges")?;
    for edge in edges {
        encode_edge(encoder, edge)?;
    }
    Ok(())
}

fn encode_embedding_request(
    encoder: &mut CanonicalEncoder,
    changes: &ChangeSet,
    embedding: EmbeddingRequest<'_>,
) -> Result<(), CanonicalDigestError> {
    match embedding {
        EmbeddingRequest::Vectorless { nodes_seen } => {
            encoder.u8(0);
            encoder.count(nodes_seen, "vectorless nodes_seen")?;
        }
        EmbeddingRequest::Configured { runtime, prepared } => {
            encoder.u8(1);
            if runtime.dimension() != prepared.dimension() {
                return Err(CanonicalDigestError::RuntimeDimension {
                    runtime: runtime.dimension().get(),
                    prepared: prepared.dimension().get(),
                });
            }
            if prepared.scope() != &changes.scope {
                return Err(CanonicalDigestError::PreparedScope);
            }

            encoder.string(runtime.model());
            encoder.u32(runtime.dimension().get());
            encoder.count(
                runtime.guard().max_input_tokens,
                "embedding max_input_tokens",
            )?;
            encoder.count(runtime.guard().margin, "embedding margin")?;
            encoder.string(runtime.token_counter().tokenizer_name());
            encoder.u8(match runtime.fallback() {
                ContentFallback::Split => 0,
                ContentFallback::Reject => 1,
            });

            encode_scope(encoder, prepared.scope());
            encoder.u32(prepared.dimension().get());
            encode_prepared_batch(encoder, prepared)?;
        }
    }
    Ok(())
}

fn encode_prepared_batch(
    encoder: &mut CanonicalEncoder,
    prepared: &PreparedEmbeddingBatch,
) -> Result<(), CanonicalDigestError> {
    let report = prepared.report();
    let inputs = prepared.inputs();
    let ineligible = report.ineligible();
    let invalid_utf8 = report.invalid_utf8();

    if report.nodes_seen() != inputs.len() + ineligible.len() + invalid_utf8.len()
        || report.eligible_count() != inputs.len() + invalid_utf8.len()
    {
        return Err(CanonicalDigestError::PreparedPartition {
            nodes_seen: report.nodes_seen(),
            eligible_count: report.eligible_count(),
            prepared_count: inputs.len(),
            invalid_utf8: invalid_utf8.len(),
            ineligible: ineligible.len(),
        });
    }

    let mut seen = BTreeSet::new();
    let mut previous: Option<&NodeId> = None;
    encoder.count(inputs.len(), "prepared inputs")?;
    for input in inputs {
        let target = input.target();
        if previous.is_some_and(|prior| node_id_cmp(prior, target.node_id()) != Ordering::Less) {
            return Err(CanonicalDigestError::PreparedInputOrder {
                node_id: target.node_id().clone(),
            });
        }
        previous = Some(target.node_id());
        insert_prepared_identity(&mut seen, target.node_id())?;
        encode_target(encoder, target);
        encoder.string(input.text());
    }

    let mut ordered_ineligible: Vec<_> = ineligible.iter().collect();
    ordered_ineligible.sort_by(|left, right| node_id_cmp(left.node_id(), right.node_id()));
    encoder.count(ordered_ineligible.len(), "ineligible embeddings")?;
    for value in ordered_ineligible {
        insert_prepared_identity(&mut seen, value.node_id())?;
        encode_node_id(encoder, value.node_id());
        encoder.u8(match value.reason() {
            EmbeddingIneligibleReason::Bookkeeping => 0,
            EmbeddingIneligibleReason::NoContent => 1,
            EmbeddingIneligibleReason::NonUtf8Source => 2,
            EmbeddingIneligibleReason::DeclaredNotUnit => 3,
        });
    }

    let mut ordered_invalid: Vec<_> = invalid_utf8.iter().collect();
    ordered_invalid
        .sort_by(|left, right| node_id_cmp(left.target().node_id(), right.target().node_id()));
    encoder.count(ordered_invalid.len(), "invalid UTF-8 embeddings")?;
    for value in ordered_invalid {
        insert_prepared_identity(&mut seen, value.target().node_id())?;
        encode_target(encoder, value.target());
        encoder.string(value.path().as_str());
        encoder.u64(value.start_byte());
        encoder.u64(value.end_byte());
        encoder.count(value.valid_up_to(), "invalid UTF-8 valid_up_to")?;
        encode_option(encoder, value.error_len().as_ref(), |encoder, value| {
            encoder
                .count(*value, "invalid UTF-8 error_len")
                .expect("usize was already representable on this platform");
        });
    }

    encoder.count(report.nodes_seen(), "preparation nodes_seen")?;
    encoder.count(report.eligible_count(), "preparation eligible_count")?;
    Ok(())
}

fn encode_node(encoder: &mut CanonicalEncoder, node: &Node) -> Result<(), CanonicalDigestError> {
    let Node {
        core,
        version,
        enrichment,
    } = node;
    encode_node_core(encoder, core)?;
    encode_window(encoder, version);
    encode_option(encoder, enrichment.as_ref(), |encoder, enrichment| {
        encode_enrichment(encoder, enrichment)
    });
    Ok(())
}

fn encode_node_core(
    encoder: &mut CanonicalEncoder,
    core: &NodeCore,
) -> Result<(), CanonicalDigestError> {
    let NodeCore {
        id,
        scope,
        kind,
        name,
        locator,
        content,
        own_content_fingerprint,
        veracity,
        embedding_rejected,
        external_calls,
        split_label,
        structural_only,
    } = core;
    encode_node_id(encoder, id);
    encode_scope(encoder, scope);
    encoder.string(kind.as_str());
    encoder.string(name.as_str());
    encode_option(encoder, locator.as_ref(), encode_locator);
    encode_option(encoder, content.as_ref(), |encoder, value| {
        encoder.string(value);
    });
    encode_option(encoder, own_content_fingerprint.as_ref(), |encoder, key| {
        encode_hash(encoder, key.as_hash());
    });
    encode_optional_f32(encoder, *veracity, "node.veracity")?;
    encoder.bool(*embedding_rejected);
    encoder.count(external_calls.len(), "node.external_calls")?;
    for ExternalCall {
        name,
        detail,
        path,
        line,
        character,
    } in external_calls
    {
        encoder.string(name);
        encoder.string(detail);
        encoder.string(path);
        encoder.u32(*line);
        encoder.u32(*character);
    }
    // The size a piece was cut at is part of what the request writes: two
    // sizes can cut a short file into byte-identical pieces that differ only
    // here.
    encode_option(encoder, split_label.as_ref(), |encoder, label| {
        encoder.string(label.label.as_str());
        encoder.u32(label.splitter_version);
        encoder.u64(label.size_chars);
    });
    // A structural-only ingest and an embedding one over the same tree build
    // identical nodes but for this label, and publish different graphs.
    encoder.bool(*structural_only);
    Ok(())
}

fn encode_edge(encoder: &mut CanonicalEncoder, edge: &Edge) -> Result<(), CanonicalDigestError> {
    let Edge {
        from,
        to,
        edge_family,
        relation_kind,
        scope,
        algo_provenance,
        confidence,
        confidence_tier,
        veracity,
        version,
        span,
    } = edge;
    encode_node_id(encoder, from);
    encode_node_id(encoder, to);
    encoder.u8(edge_family_tag(*edge_family));
    encode_option(encoder, relation_kind.as_ref(), |encoder, value| {
        encoder.string(value.as_str());
    });
    encode_scope(encoder, scope);
    encoder.string(algo_provenance.as_str());
    encode_f32(encoder, *confidence, "edge.confidence")?;
    encoder.u8(match confidence_tier {
        ConfidenceTier::Extracted => 0,
        ConfidenceTier::Inferred => 1,
        ConfidenceTier::Ambiguous => 2,
    });
    encode_optional_f32(encoder, *veracity, "edge.veracity")?;
    encode_window(encoder, version);
    encode_option(encoder, span.as_ref(), |encoder, span| {
        encoder.u32(span.ordinal);
        encoder.u64(span.start);
        encoder.u64(span.end);
    });
    Ok(())
}

fn encode_locator(encoder: &mut CanonicalEncoder, locator: &Locator) {
    let Locator {
        file_path,
        start_byte,
        end_byte,
        start_line,
        start_col,
        end_line,
        end_col,
        region_hash,
        file_raw_hash,
        file_norm_hash,
    } = locator;
    encoder.string(file_path.as_str());
    encoder.u64(*start_byte);
    encoder.u64(*end_byte);
    encoder.u32(*start_line);
    encoder.u32(*start_col);
    encoder.u32(*end_line);
    encoder.u32(*end_col);
    encode_hash(encoder, region_hash);
    encode_hash(encoder, file_raw_hash);
    encode_hash(encoder, file_norm_hash);
}

fn encode_enrichment(encoder: &mut CanonicalEncoder, enrichment: &Enrichment) {
    let Enrichment {
        algo_provenance,
        algo_version,
        review_due,
        last_reviewed_at,
        review_pass,
        status,
        summary,
    } = enrichment;
    encoder.string(algo_provenance.as_str());
    encoder.string(algo_version.as_str());
    encoder.bool(*review_due);
    encode_option(
        encoder,
        last_reviewed_at.as_ref(),
        |encoder, reviewed_at| {
            encoder.i32(reviewed_at.year());
            encoder.u16(reviewed_at.ordinal());
            encoder.u8(reviewed_at.hour());
            encoder.u8(reviewed_at.minute());
            encoder.u8(reviewed_at.second());
            encoder.u32(reviewed_at.nanosecond());
            let offset = reviewed_at.offset();
            encoder.i8(offset.whole_hours());
            encoder.i8(offset.minutes_past_hour());
            encoder.i8(offset.seconds_past_minute());
        },
    );
    encoder.u32(*review_pass);
    encoder.u8(match status {
        EnrichmentStatus::Enriched => 0,
        EnrichmentStatus::EnrichmentIneligible => 1,
    });
    encoder.string(summary);
}

fn encode_embedding_write(
    encoder: &mut CanonicalEncoder,
    write: &EmbeddingWrite,
) -> Result<(), CanonicalDigestError> {
    let EmbeddingWrite {
        node_id,
        facet,
        expected_version_start,
        expected_content_fingerprint,
        outcome,
    } = write;
    encode_node_id(encoder, node_id);
    encoder.u8(match facet {
        EmbeddingFacet::Content => 0,
        EmbeddingFacet::Summary => 1,
    });
    encode_snapshot(encoder, expected_version_start);
    encode_hash(encoder, expected_content_fingerprint);
    match outcome {
        EmbeddingOutcome::Embedded(vector) => {
            encoder.u8(0);
            encoder.count(vector.len(), "embedding vector")?;
            for value in vector {
                encode_f32(encoder, *value, "embedding vector component")?;
            }
        }
        EmbeddingOutcome::RejectedOverCap => encoder.u8(1),
    }
    Ok(())
}

fn encode_artifact(encoder: &mut CanonicalEncoder, artifact: &ArtifactRef) {
    let ArtifactRef {
        artifact_id,
        branch,
    } = artifact;
    encoder.string(artifact_id.as_str());
    encoder.string(branch.as_str());
}

fn encode_scope(encoder: &mut CanonicalEncoder, scope: &Scope) {
    match scope {
        Scope::Artifact(artifact) => {
            encoder.u8(0);
            encode_artifact(encoder, artifact);
        }
        Scope::Corpus => encoder.u8(1),
    }
}

fn encode_window(encoder: &mut CanonicalEncoder, window: &SnapshotWindow) {
    let SnapshotWindow {
        version_start,
        version_end,
    } = window;
    encode_snapshot(encoder, version_start);
    encode_option(encoder, version_end.as_ref(), encode_snapshot);
}

fn encode_target(encoder: &mut CanonicalEncoder, target: &crate::embedding::EmbeddingTarget) {
    encode_node_id(encoder, target.node_id());
    encode_snapshot(encoder, &target.version_start());
    encode_hash(encoder, target.content_fingerprint());
}

fn encode_snapshot(encoder: &mut CanonicalEncoder, snapshot: &Snapshot) {
    encoder.i64(snapshot.value());
}

fn encode_publication_mapping(encoder: &mut CanonicalEncoder, mapping: Option<&SnapshotVersion>) {
    encoder.bytes(PUBLICATION_MAPPING_DOMAIN);
    encoder.u32(PUBLICATION_MAPPING_SCHEMA_VERSION);
    encode_option(encoder, mapping, |encoder, mapping| {
        encode_snapshot(encoder, &mapping.snapshot);
        encode_option(encoder, mapping.version.as_ref(), |encoder, release| {
            encoder.string(release.scheme.as_str());
            encoder.i64(release.value);
        });
        encode_option(encoder, mapping.label.as_ref(), |encoder, label| {
            encoder.string(label);
        });
        encode_option(encoder, mapping.git_hash.as_ref(), |encoder, git_hash| {
            encoder.string(git_hash);
        });
    });
}

fn encode_node_id(encoder: &mut CanonicalEncoder, node_id: &NodeId) {
    encoder.string(node_id.as_str());
}

fn encode_hash(encoder: &mut CanonicalEncoder, hash: &HashHex) {
    encoder.string(hash.as_str());
}

fn encode_option<T>(
    encoder: &mut CanonicalEncoder,
    value: Option<&T>,
    encode: impl FnOnce(&mut CanonicalEncoder, &T),
) {
    match value {
        None => encoder.u8(0),
        Some(value) => {
            encoder.u8(1);
            encode(encoder, value);
        }
    }
}

fn encode_optional_f32(
    encoder: &mut CanonicalEncoder,
    value: Option<f32>,
    field: &'static str,
) -> Result<(), CanonicalDigestError> {
    match value {
        None => encoder.u8(0),
        Some(value) => {
            encoder.u8(1);
            encode_f32(encoder, value, field)?;
        }
    }
    Ok(())
}

fn encode_f32(
    encoder: &mut CanonicalEncoder,
    value: f32,
    field: &'static str,
) -> Result<(), CanonicalDigestError> {
    if !value.is_finite() {
        return Err(CanonicalDigestError::NonFiniteFloat {
            field,
            bits: value.to_bits(),
        });
    }
    let canonical = if value == 0.0 { 0.0 } else { value };
    encoder.u32(canonical.to_bits());
    Ok(())
}

fn node_id_cmp(left: &NodeId, right: &NodeId) -> Ordering {
    left.as_str().as_bytes().cmp(right.as_str().as_bytes())
}

fn edge_family_tag(family: EdgeFamily) -> u8 {
    match family {
        EdgeFamily::Contains => 0,
        EdgeFamily::DependsOn => 1,
        EdgeFamily::DefinesValueOf => 2,
    }
}

fn edge_identity_cmp(left: &Edge, right: &Edge) -> Ordering {
    node_id_cmp(&left.from, &right.from)
        .then_with(|| node_id_cmp(&left.to, &right.to))
        .then_with(|| edge_family_tag(left.edge_family).cmp(&edge_family_tag(right.edge_family)))
        .then_with(|| {
            option_str_cmp(
                left.relation_kind.as_deref(),
                right.relation_kind.as_deref(),
            )
        })
}

fn option_str_cmp(left: Option<&str>, right: Option<&str>) -> Ordering {
    match (left, right) {
        (None, None) => Ordering::Equal,
        (None, Some(_)) => Ordering::Less,
        (Some(_), None) => Ordering::Greater,
        (Some(left), Some(right)) => left.as_bytes().cmp(right.as_bytes()),
    }
}

fn reject_duplicate_nodes(nodes: &[&Node]) -> Result<(), CanonicalDigestError> {
    for pair in nodes.windows(2) {
        if pair[0].core.id == pair[1].core.id {
            return Err(CanonicalDigestError::DuplicateNode {
                node_id: pair[0].core.id.clone(),
            });
        }
    }
    Ok(())
}

fn reject_duplicate_edges(edges: &[&Edge]) -> Result<(), CanonicalDigestError> {
    for pair in edges.windows(2) {
        if edge_identity_cmp(pair[0], pair[1]) == Ordering::Equal {
            return Err(CanonicalDigestError::DuplicateEdge {
                from: pair[0].from.clone(),
                to: pair[0].to.clone(),
            });
        }
    }
    Ok(())
}

fn reject_duplicate_writes(writes: &[&EmbeddingWrite]) -> Result<(), CanonicalDigestError> {
    for pair in writes.windows(2) {
        if pair[0].node_id == pair[1].node_id && pair[0].facet == pair[1].facet {
            return Err(CanonicalDigestError::DuplicateEmbedding {
                node_id: pair[0].node_id.clone(),
            });
        }
    }
    Ok(())
}

fn insert_prepared_identity<'a>(
    seen: &mut BTreeSet<&'a str>,
    node_id: &'a NodeId,
) -> Result<(), CanonicalDigestError> {
    if !seen.insert(node_id.as_str()) {
        return Err(CanonicalDigestError::DuplicatePreparedIdentity {
            node_id: node_id.clone(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32;

    use camino::Utf8PathBuf;
    use hylla_llm::{BoundedEmbedder, CL100K_BASE, FallbackPolicy, GuardConfig, TokenCounter};
    use hylla_model::{NodeIdBuilder, ReleaseStamp, SnapshotWindow, VersionScheme};
    use smol_str::SmolStr;

    use super::*;
    use crate::embedding::{
        EmbeddingCapability, EmbeddingPlan, EmbeddingUnits, plan_content_embeddings,
        resolve_embedding_inputs,
    };

    /// Hylla's own client for `provider/model`. A digest never embeds, so the
    /// unroutable address is never dialled.
    fn never_dialled_embedder() -> BoundedEmbedder {
        hylla_llm::OpenAiCompat::bounded(
            "http://127.0.0.1:1/v1",
            "provider/model",
            None,
            std::time::Duration::from_secs(30),
            std::time::Duration::from_secs(5),
            hylla_llm::DeclaredWidth {
                width: NonZeroU32::new(2).unwrap(),
                request: false,
            },
        )
        .unwrap()
    }

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("a", "main").unwrap()
    }

    fn scope() -> Scope {
        Scope::Artifact(artifact())
    }

    fn node(name: &str, content: Option<&str>) -> Node {
        let artifact = artifact();
        Node {
            core: NodeCore {
                id: NodeIdBuilder::new(&artifact).segment(name).build(),
                scope: Scope::Artifact(artifact),
                // A builder kind: no parser declaration is needed to plan it.
                kind: SmolStr::from("doc.Section"),
                name: SmolStr::from(name),
                locator: None,
                content: content.map(str::to_owned),
                veracity: None,
                own_content_fingerprint: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    fn rich_node(name: &str) -> Node {
        let mut node = node(name, Some("text"));
        node.core.locator = Some(Locator {
            file_path: Utf8PathBuf::from("src/lib.rs"),
            start_byte: 1,
            end_byte: 5,
            start_line: 2,
            start_col: 3,
            end_line: 4,
            end_col: 5,
            region_hash: HashHex::parse("1111111111111111").unwrap(),
            file_raw_hash: HashHex::parse("2222222222222222").unwrap(),
            file_norm_hash: HashHex::parse("3333333333333333").unwrap(),
        });
        node.core.veracity = Some(0.5);
        node.enrichment = Some(Enrichment {
            algo_provenance: SmolStr::from("summary@1"),
            algo_version: SmolStr::from("v1"),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: EnrichmentStatus::Enriched,
            summary: "summary".to_owned(),
        });
        node
    }

    fn edge(from: &Node, to: &Node) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::Contains,
            relation_kind: None,
            scope: scope(),
            algo_provenance: SmolStr::from("test@1"),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            version: SnapshotWindow::open(Snapshot::new(1)),
        }
    }

    fn change_set(nodes: Vec<Node>, edges: Vec<Edge>, paths: &[&str]) -> ChangeSet {
        ChangeSet {
            scope: scope(),
            evict_file_paths: paths.iter().map(Utf8PathBuf::from).collect(),
            nodes,
            edges,
        }
    }

    fn vectorless_digest(
        artifact: &ArtifactRef,
        changes: &ChangeSet,
    ) -> Result<IngestDigest, CanonicalDigestError> {
        request_digest(RequestDigestInput {
            artifact,
            expected_base: Some(Snapshot::new(0)),
            candidate: Snapshot::new(1),
            publication_mapping: None,
            changes,
            geometry_effects: &[],
            retained_nodes: &[],
            authoritative_outbound_sources: &[],
            retained_summary_invalidations: &[],
            embedding: EmbeddingRequest::Vectorless {
                nodes_seen: changes.nodes.len(),
            },
        })
    }

    #[test]
    fn replacement_due_digest_binds_exact_generation_and_is_order_independent() {
        let artifact = artifact();
        let changes = change_set(vec![], vec![], &[]);
        let first = hylla_storage::RetainedSummaryInvalidation {
            node_id: node("a", Some("a")).core.id,
            expected_uuid: "11111111-1111-4111-8111-111111111111".into(),
            expected_version_start: Snapshot::new(0),
            expected_content_fingerprint: HashHex::parse("0123456789abcdef").unwrap(),
        };
        let mut second = first.clone();
        second.node_id = node("b", Some("b")).core.id;
        let digest = |targets: &[_]| {
            request_digest(RequestDigestInput {
                artifact: &artifact,
                expected_base: Some(Snapshot::new(0)),
                candidate: Snapshot::new(1),
                publication_mapping: None,
                changes: &changes,
                geometry_effects: &[],
                retained_nodes: &[],
                authoritative_outbound_sources: &[],
                retained_summary_invalidations: targets,
                embedding: EmbeddingRequest::Vectorless { nodes_seen: 0 },
            })
            .unwrap()
        };
        assert_ne!(digest(&[]), digest(std::slice::from_ref(&first)));
        assert_eq!(
            digest(&[first.clone(), second.clone()]),
            digest(&[second, first.clone()])
        );
        for field in ["uuid", "start", "fingerprint", "id"] {
            let mut changed = first.clone();
            match field {
                "uuid" => changed.expected_uuid.push('x'),
                "start" => changed.expected_version_start = Snapshot::new(2),
                "fingerprint" => {
                    changed.expected_content_fingerprint =
                        HashHex::parse("fedcba9876543210").unwrap()
                }
                "id" => changed.node_id = node("different", Some("a")).core.id,
                _ => unreachable!(),
            }
            assert_ne!(
                digest(std::slice::from_ref(&first)),
                digest(&[changed]),
                "{field}"
            );
        }
    }

    fn write(node_id: NodeId, vector: Vec<f32>) -> EmbeddingWrite {
        EmbeddingWrite {
            node_id,
            facet: EmbeddingFacet::Content,
            expected_version_start: Snapshot::new(1),
            expected_content_fingerprint: HashHex::parse("0123456789abcdef").unwrap(),
            outcome: EmbeddingOutcome::Embedded(vector),
        }
    }

    #[test]
    fn geometry_effect_coordinates_target_window_and_guard_bind_request() {
        let artifact = artifact();
        let changes = change_set(vec![node("n", Some("text"))], vec![], &[]);
        let effect = hylla_storage::CandidatePlacementEffect {
            target: hylla_storage::CandidatePlacementTarget::CandidateNew(
                changes.nodes[0].core.id.clone(),
            ),
            expected: None,
            coordinates: hylla_storage::PlacementCoordinates {
                file_path: "src/lib.rs".into(),
                start_byte: 0,
                end_byte: 10,
                start_line: 1,
                start_col: 0,
                end_line: 1,
                end_col: 10,
            },
            valid_during: hylla_model::PlacementWindow::snapshot(SnapshotWindow::open(
                Snapshot::new(1),
            ))
            .unwrap(),
        };
        let digest = |effects: &[hylla_storage::CandidatePlacementEffect]| {
            request_digest(RequestDigestInput {
                artifact: &artifact,
                changes: &changes,
                expected_base: Some(Snapshot::new(0)),
                candidate: Snapshot::new(1),
                publication_mapping: None,
                retained_nodes: &[],
                geometry_effects: effects,
                authoritative_outbound_sources: &[],
                retained_summary_invalidations: &[],
                embedding: EmbeddingRequest::Vectorless { nodes_seen: 1 },
            })
            .unwrap()
        };
        let original = digest(std::slice::from_ref(&effect));
        assert_ne!(original, digest(&[]));
        let write = |request: &IngestDigest| {
            write_digest(
                request,
                &[],
                hylla_storage::INGEST_RECEIPT_PAYLOAD_VERSION,
                b"geometry receipt",
            )
            .unwrap()
        };
        assert_eq!(original, digest(std::slice::from_ref(&effect)));
        assert_eq!(
            write(&original),
            write(&digest(std::slice::from_ref(&effect)))
        );
        assert_ne!(
            write(&original),
            write(&digest(&[])),
            "omitting geometry must change physical write identity as well as request identity"
        );
        for field in 0..9 {
            let mut changed = effect.clone();
            match field {
                0 => changed.coordinates.file_path = "src/other.rs".into(),
                1 => changed.coordinates.start_byte = 1,
                2 => changed.coordinates.end_byte = 11,
                3 => changed.coordinates.start_line = 2,
                4 => changed.coordinates.start_col = 1,
                5 => changed.coordinates.end_line = 2,
                6 => changed.coordinates.end_col = 11,
                7 => {
                    changed.valid_during = hylla_model::PlacementWindow::snapshot(
                        SnapshotWindow::open(Snapshot::new(2)),
                    )
                    .unwrap()
                }
                8 => {
                    changed.target = hylla_storage::CandidatePlacementTarget::Existing(
                        hylla_storage::CandidateGenerationGuard {
                            node_id: changes.nodes[0].core.id.clone(),
                            expected_uuid: "12345678-9abc-4def-8123-456789abcdef".into(),
                            expected_version_start: Snapshot::new(0),
                        },
                    )
                }
                _ => unreachable!(),
            }
            assert_ne!(original, digest(&[changed]), "field {field}");
        }
        let mut guarded = effect.clone();
        guarded.expected = Some(hylla_storage::StoredPlacement {
            uuid: hylla_model::GenerationId::parse("23456789-abcd-4ef0-9234-56789abcdef0").unwrap(),
            node_id: changes.nodes[0].core.id.clone(),
            placement: hylla_model::Placement {
                geometry: effect.coordinates.for_generation(
                    hylla_model::GenerationId::parse("12345678-9abc-4def-8123-456789abcdef")
                        .unwrap(),
                ),
                valid_during: effect.valid_during,
            },
        });
        assert_ne!(original, digest(&[guarded]));
    }

    #[test]
    fn own_content_fingerprint_is_bound_to_the_request() {
        let artifact = artifact();
        let mut changes = change_set(vec![node("n", Some("text"))], vec![], &[]);
        let unknown = vectorless_digest(&artifact, &changes).unwrap();
        changes.nodes[0].core.own_content_fingerprint = Some(
            hylla_model::OwnContentFingerprint::from_unit_bytes(b"owned"),
        );
        let known = vectorless_digest(&artifact, &changes).unwrap();
        assert_ne!(unknown, known);
        changes.nodes[0].core.own_content_fingerprint = Some(
            hylla_model::OwnContentFingerprint::from_unit_bytes(b"other"),
        );
        assert_ne!(known, vectorless_digest(&artifact, &changes).unwrap());
        changes.nodes[0].core.own_content_fingerprint = None;
        assert_eq!(unknown, vectorless_digest(&artifact, &changes).unwrap());
    }

    #[test]
    fn retained_and_authoritative_guards_bind_canonical_request_and_write_identity() {
        let artifact = artifact();
        let changes = change_set(vec![], vec![], &["src/lib.rs"]);
        let guard = hylla_storage::CandidateGenerationGuard {
            node_id: node("b", Some("b")).core.id,
            expected_uuid: "generation-b".into(),
            expected_version_start: Snapshot::new(0),
        };
        let keep = hylla_storage::RetainedCandidateNode {
            generation: guard.clone(),
            file_path: "src/lib.rs".into(),
            expected_own_content: hylla_model::OwnContentFingerprint::from_unit_bytes(b"b"),
        };
        let digest = |retained: &[_], sources: &[_]| {
            request_digest(RequestDigestInput {
                artifact: &artifact,
                expected_base: Some(Snapshot::new(0)),
                candidate: Snapshot::new(1),
                publication_mapping: None,
                changes: &changes,
                geometry_effects: &[],
                retained_nodes: retained,
                authoritative_outbound_sources: sources,
                retained_summary_invalidations: &[],
                embedding: EmbeddingRequest::Vectorless { nodes_seen: 0 },
            })
            .unwrap()
        };
        let initial = digest(&[], &[]);
        let retained = digest(std::slice::from_ref(&keep), &[]);
        let authoritative = digest(&[], std::slice::from_ref(&guard));
        assert_ne!(initial, retained);
        assert_ne!(initial, authoritative);
        let mut changed = keep.clone();
        changed.generation.expected_uuid = "other".into();
        assert_ne!(retained, digest(&[changed], &[]));
        let mut changed = keep.clone();
        changed.expected_own_content =
            hylla_model::OwnContentFingerprint::from_unit_bytes(b"other");
        assert_ne!(retained, digest(&[changed], &[]));
        let mut changed = keep.clone();
        changed.file_path = "other.rs".into();
        assert_ne!(retained, digest(&[changed], &[]));
        let mut changed = guard.clone();
        changed.expected_version_start = Snapshot::new(-1);
        assert_ne!(authoritative, digest(&[], &[changed]));
        assert_ne!(
            write_digest(&initial, &[], 1, b"seed").unwrap(),
            write_digest(&retained, &[], 1, b"seed").unwrap()
        );
        let mut second = keep.clone();
        second.generation.node_id = node("d", Some("d")).core.id;
        assert_eq!(
            digest(&[keep.clone(), second.clone()], &[]),
            digest(&[second, keep], &[])
        );
    }

    #[test]
    fn retained_summary_invalidations_are_bound_to_the_request() {
        let artifact = artifact();
        let changes = change_set(vec![node("n", Some("text"))], vec![], &[]);
        let invalidation = hylla_storage::RetainedSummaryInvalidation {
            node_id: changes.nodes[0].core.id.clone(),
            expected_uuid: "11111111-1111-4111-8111-111111111111".into(),
            expected_version_start: Snapshot::new(0),
            expected_content_fingerprint: changes.nodes[0].core.content_fingerprint(),
        };
        let digest = |invalidations: &[_]| {
            request_digest(RequestDigestInput {
                artifact: &artifact,
                expected_base: Some(Snapshot::new(0)),
                candidate: Snapshot::new(1),
                publication_mapping: None,
                changes: &changes,
                geometry_effects: &[],
                retained_nodes: &[],
                authoritative_outbound_sources: &[],
                retained_summary_invalidations: invalidations,
                embedding: EmbeddingRequest::Vectorless { nodes_seen: 1 },
            })
            .unwrap()
        };
        assert_ne!(digest(&[]), digest(std::slice::from_ref(&invalidation)));
        let mut changed = invalidation.clone();
        changed.expected_version_start = Snapshot::new(-1);
        assert_ne!(digest(&[invalidation]), digest(&[changed]));
    }

    #[test]
    fn request_and_write_digests_are_retry_stable() {
        let artifact = artifact();
        let changes = change_set(vec![node("n", Some("text"))], vec![], &["src/lib.rs"]);
        let request = vectorless_digest(&artifact, &changes).unwrap();
        assert_eq!(
            request,
            vectorless_digest(&artifact, &changes).unwrap(),
            "an exact logical request must reconstruct the same digest"
        );
        let write = write(changes.nodes[0].core.id.clone(), vec![0.25, -0.5]);
        assert_eq!(
            write_digest(&request, std::slice::from_ref(&write), 1, b"seed").unwrap(),
            write_digest(&request, &[write], 1, b"seed").unwrap(),
            "exact winning bytes and receipt seed must reconstruct the same digest"
        );
    }

    fn vectorless_digest_with_publication(
        artifact: &ArtifactRef,
        changes: &ChangeSet,
        mapping: Option<&SnapshotVersion>,
    ) -> IngestDigest {
        request_digest(RequestDigestInput {
            artifact,
            expected_base: Some(Snapshot::new(0)),
            candidate: Snapshot::new(1),
            publication_mapping: mapping,
            changes,
            geometry_effects: &[],
            retained_nodes: &[],
            authoritative_outbound_sources: &[],
            retained_summary_invalidations: &[],
            embedding: EmbeddingRequest::Vectorless {
                nodes_seen: changes.nodes.len(),
            },
        })
        .unwrap()
    }

    #[test]
    fn publication_mapping_option_and_every_field_are_canonically_bound() {
        let artifact = artifact();
        let changes = change_set(vec![node("n", Some("text"))], vec![], &[]);
        let baseline_mapping = SnapshotVersion {
            snapshot: Snapshot::new(1),
            version: Some(ReleaseStamp {
                scheme: VersionScheme::SemverBitpack,
                value: 7,
            }),
            label: Some("rc.1".to_owned()),
            git_hash: Some("0123456789abcdef".to_owned()),
        };
        let baseline =
            vectorless_digest_with_publication(&artifact, &changes, Some(&baseline_mapping));
        assert_eq!(
            baseline,
            vectorless_digest_with_publication(&artifact, &changes, Some(&baseline_mapping)),
            "an exact publication retry must reconstruct the same logical digest"
        );
        assert_ne!(
            vectorless_digest_with_publication(&artifact, &changes, None),
            baseline,
            "None and Some publication domains must remain distinct"
        );

        let mut changed = baseline_mapping.clone();
        changed.snapshot = Snapshot::new(2);
        assert_ne!(
            vectorless_digest_with_publication(&artifact, &changes, Some(&changed)),
            baseline,
            "mapping snapshot is authoritative"
        );

        let mut changed = baseline_mapping.clone();
        changed.version = None;
        assert_ne!(
            vectorless_digest_with_publication(&artifact, &changes, Some(&changed)),
            baseline,
            "release Option presence is authoritative"
        );

        let mut changed = baseline_mapping.clone();
        changed.version.as_mut().unwrap().scheme = VersionScheme::GitOrdinal;
        assert_ne!(
            vectorless_digest_with_publication(&artifact, &changes, Some(&changed)),
            baseline,
            "release scheme stable token is authoritative"
        );

        let mut changed = baseline_mapping.clone();
        changed.version.as_mut().unwrap().value = 8;
        assert_ne!(
            vectorless_digest_with_publication(&artifact, &changes, Some(&changed)),
            baseline,
            "release value is authoritative"
        );

        let mut changed = baseline_mapping.clone();
        changed.label = None;
        assert_ne!(
            vectorless_digest_with_publication(&artifact, &changes, Some(&changed)),
            baseline,
            "label Option presence is authoritative"
        );

        let mut changed = baseline_mapping.clone();
        changed.label = Some("rc.2".to_owned());
        assert_ne!(
            vectorless_digest_with_publication(&artifact, &changes, Some(&changed)),
            baseline,
            "label bytes are authoritative"
        );

        let mut changed = baseline_mapping.clone();
        changed.git_hash = None;
        assert_ne!(
            vectorless_digest_with_publication(&artifact, &changes, Some(&changed)),
            baseline,
            "git-hash Option presence is authoritative"
        );

        let mut changed = baseline_mapping;
        changed.git_hash = Some("fedcba9876543210".to_owned());
        assert_ne!(
            vectorless_digest_with_publication(&artifact, &changes, Some(&changed)),
            baseline,
            "git-hash bytes are authoritative"
        );
    }

    #[test]
    fn framing_distinguishes_collision_shaped_boundaries_and_option_tags() {
        let artifact = artifact();
        let left = change_set(vec![node("ab", Some("c"))], vec![], &[]);
        let right = change_set(vec![node("a", Some("bc"))], vec![], &[]);
        assert_ne!(
            vectorless_digest(&artifact, &left).unwrap(),
            vectorless_digest(&artifact, &right).unwrap()
        );

        let none = change_set(vec![node("n", None)], vec![], &[]);
        let empty = change_set(vec![node("n", Some(""))], vec![], &[]);
        assert_ne!(
            vectorless_digest(&artifact, &none).unwrap(),
            vectorless_digest(&artifact, &empty).unwrap()
        );

        let nul = change_set(vec![node("n\0x", Some("é\u{1f}"))], vec![], &[]);
        assert_ne!(
            vectorless_digest(&artifact, &nul).unwrap(),
            vectorless_digest(&artifact, &left).unwrap()
        );
    }

    #[test]
    fn artifact_fields_are_framed_instead_of_using_ambiguous_display() {
        let first = ArtifactRef::new("a@b", "c").unwrap();
        let second = ArtifactRef::new("a", "b@c").unwrap();
        assert_eq!(first.to_string(), second.to_string());
        let changes = ChangeSet {
            scope: Scope::Corpus,
            evict_file_paths: vec![],
            nodes: vec![],
            edges: vec![],
        };
        assert_ne!(
            vectorless_digest(&first, &changes).unwrap(),
            vectorless_digest(&second, &changes).unwrap()
        );
    }

    #[test]
    fn unordered_changeset_collections_are_canonical_but_duplicates_fail() {
        let artifact = artifact();
        let a = node("a", Some("a"));
        let b = node("b", Some("b"));
        let ab = edge(&a, &b);
        let ba = edge(&b, &a);
        let first = change_set(
            vec![a.clone(), b.clone()],
            vec![ab.clone(), ba.clone()],
            &["z", "a"],
        );
        let second = change_set(vec![b.clone(), a.clone()], vec![ba, ab], &["a", "z"]);
        assert_eq!(
            vectorless_digest(&artifact, &first).unwrap(),
            vectorless_digest(&artifact, &second).unwrap()
        );
        let duplicate_path = change_set(vec![b.clone()], vec![], &["a", "a"]);
        let one_path = change_set(vec![b.clone()], vec![], &["a"]);
        assert_ne!(
            vectorless_digest(&artifact, &duplicate_path).unwrap(),
            vectorless_digest(&artifact, &one_path).unwrap()
        );

        let duplicate_node = change_set(vec![a.clone(), a], vec![], &[]);
        assert!(matches!(
            vectorless_digest(&artifact, &duplicate_node),
            Err(CanonicalDigestError::DuplicateNode { .. })
        ));
        let duplicate_edge = change_set(vec![], vec![edge(&b, &b), edge(&b, &b)], &[]);
        assert!(matches!(
            vectorless_digest(&artifact, &duplicate_edge),
            Err(CanonicalDigestError::DuplicateEdge { .. })
        ));
    }

    #[test]
    fn every_structural_field_family_affects_the_request() {
        let artifact = artifact();
        let base_node = node("a", Some("text"));
        let base = change_set(vec![base_node.clone()], vec![], &[]);
        let baseline = vectorless_digest(&artifact, &base).unwrap();

        let mut changed = base.clone();
        changed.nodes[0].core.name = SmolStr::from("other");
        assert_ne!(baseline, vectorless_digest(&artifact, &changed).unwrap());
        changed = base.clone();
        changed.nodes[0].core.embedding_rejected = true;
        assert_ne!(baseline, vectorless_digest(&artifact, &changed).unwrap());
        changed = base.clone();
        changed.nodes[0].version.version_end = Some(Snapshot::new(2));
        assert_ne!(baseline, vectorless_digest(&artifact, &changed).unwrap());
        changed = base.clone();
        changed.evict_file_paths.push(Utf8PathBuf::from(""));
        assert_ne!(baseline, vectorless_digest(&artifact, &changed).unwrap());

        let with_edge = change_set(
            vec![base_node.clone(), node("b", Some("b"))],
            vec![edge(&base_node, &node("b", Some("b")))],
            &[],
        );
        let mut changed_edge = with_edge.clone();
        changed_edge.edges[0].confidence_tier = ConfidenceTier::Inferred;
        assert_ne!(
            vectorless_digest(&artifact, &with_edge).unwrap(),
            vectorless_digest(&artifact, &changed_edge).unwrap()
        );
    }

    #[test]
    fn locator_enrichment_and_edge_persisted_fields_are_all_bound() {
        let artifact = artifact();
        let first = rich_node("a");
        let second = rich_node("b");
        let base = change_set(
            vec![first.clone(), second.clone()],
            vec![edge(&first, &second)],
            &[],
        );
        let baseline = vectorless_digest(&artifact, &base).unwrap();

        macro_rules! node_flip {
            ($mutation:expr) => {{
                let mut changed = base.clone();
                $mutation(&mut changed.nodes[0]);
                assert_ne!(
                    baseline,
                    vectorless_digest(&artifact, &changed).unwrap(),
                    stringify!($mutation)
                );
            }};
        }
        node_flip!(|node: &mut Node| node.core.kind = SmolStr::from("code.Struct"));
        node_flip!(|node: &mut Node| node.core.content = Some("other".to_owned()));
        node_flip!(|node: &mut Node| node.core.veracity = Some(0.75));
        let label = hylla_model::SplitLabel {
            label: "plain-text".into(),
            splitter_version: 1,
            size_chars: 40,
        };
        node_flip!(|node: &mut Node| node.core.split_label = Some(label.clone()));
        node_flip!(|node: &mut Node| node.core.structural_only = true);
        node_flip!(
            |node: &mut Node| node.core.locator.as_mut().unwrap().file_path =
                Utf8PathBuf::from("src/other.rs")
        );
        node_flip!(|node: &mut Node| node.core.locator.as_mut().unwrap().start_byte = 2);
        node_flip!(|node: &mut Node| node.core.locator.as_mut().unwrap().end_byte = 6);
        node_flip!(|node: &mut Node| node.core.locator.as_mut().unwrap().start_line = 3);
        node_flip!(|node: &mut Node| node.core.locator.as_mut().unwrap().start_col = 4);
        node_flip!(|node: &mut Node| node.core.locator.as_mut().unwrap().end_line = 5);
        node_flip!(|node: &mut Node| node.core.locator.as_mut().unwrap().end_col = 6);
        node_flip!(
            |node: &mut Node| node.core.locator.as_mut().unwrap().region_hash =
                HashHex::parse("aaaaaaaaaaaaaaaa").unwrap()
        );
        node_flip!(
            |node: &mut Node| node.core.locator.as_mut().unwrap().file_raw_hash =
                HashHex::parse("bbbbbbbbbbbbbbbb").unwrap()
        );
        node_flip!(
            |node: &mut Node| node.core.locator.as_mut().unwrap().file_norm_hash =
                HashHex::parse("cccccccccccccccc").unwrap()
        );
        node_flip!(
            |node: &mut Node| node.enrichment.as_mut().unwrap().algo_provenance =
                SmolStr::from("summary@2")
        );
        node_flip!(
            |node: &mut Node| node.enrichment.as_mut().unwrap().algo_version = SmolStr::from("v2")
        );
        node_flip!(|node: &mut Node| node.enrichment.as_mut().unwrap().review_due = true);
        node_flip!(|node: &mut Node| node.enrichment.as_mut().unwrap().review_pass = 2);
        node_flip!(|node: &mut Node| node.enrichment.as_mut().unwrap().status =
            EnrichmentStatus::EnrichmentIneligible);
        node_flip!(
            |node: &mut Node| node.enrichment.as_mut().unwrap().summary =
                "other summary".to_owned()
        );

        macro_rules! edge_flip {
            ($mutation:expr) => {{
                let mut changed = base.clone();
                $mutation(&mut changed.edges[0]);
                assert_ne!(
                    baseline,
                    vectorless_digest(&artifact, &changed).unwrap(),
                    stringify!($mutation)
                );
            }};
        }
        edge_flip!(|edge: &mut Edge| edge.edge_family = EdgeFamily::DefinesValueOf);
        edge_flip!(|edge: &mut Edge| edge.relation_kind = Some(SmolStr::from("calls")));
        edge_flip!(|edge: &mut Edge| edge.scope = Scope::Corpus);
        edge_flip!(|edge: &mut Edge| edge.algo_provenance = SmolStr::from("other@1"));
        edge_flip!(|edge: &mut Edge| edge.confidence = 0.75);
        edge_flip!(|edge: &mut Edge| edge.confidence_tier = ConfidenceTier::Ambiguous);
        edge_flip!(|edge: &mut Edge| edge.veracity = Some(0.5));
        edge_flip!(|edge: &mut Edge| edge.version.version_start = Snapshot::new(2));
        edge_flip!(|edge: &mut Edge| edge.version.version_end = Some(Snapshot::new(3)));
        let spanned = |ordinal, start, end| {
            move |edge: &mut Edge| {
                edge.edge_family = EdgeFamily::Contains;
                edge.relation_kind = None;
                edge.span = Some(hylla_model::ContainsSpan {
                    ordinal,
                    start,
                    end,
                });
            }
        };
        let mut contains = base.clone();
        spanned(0, 0, 0)(&mut contains.edges[0]);
        let contains_digest = vectorless_digest(&artifact, &contains).unwrap();
        for flip in [spanned(1, 0, 0), spanned(0, 1, 1), spanned(0, 0, 1)] {
            let mut changed = base.clone();
            flip(&mut changed.edges[0]);
            assert_ne!(
                contains_digest,
                vectorless_digest(&artifact, &changed).unwrap()
            );
        }
        let mut spanless = contains.clone();
        spanless.edges[0].span = None;
        assert_ne!(
            contains_digest,
            vectorless_digest(&artifact, &spanless).unwrap()
        );
    }

    #[test]
    fn write_order_is_canonical_and_duplicate_nodes_fail() {
        let artifact = artifact();
        let changes = change_set(
            vec![node("a", Some("a")), node("b", Some("b"))],
            vec![],
            &[],
        );
        let request = vectorless_digest(&artifact, &changes).unwrap();
        let a = write(changes.nodes[0].core.id.clone(), vec![1.0]);
        let b = write(changes.nodes[1].core.id.clone(), vec![2.0]);
        assert_eq!(
            write_digest(&request, &[a.clone(), b.clone()], 1, b"seed").unwrap(),
            write_digest(&request, &[b, a.clone()], 1, b"seed").unwrap()
        );
        assert!(matches!(
            write_digest(&request, &[a.clone(), a], 1, b"seed"),
            Err(CanonicalDigestError::DuplicateEmbedding { .. })
        ));
    }

    #[test]
    fn finite_floats_are_bit_exact_with_storage_zero_normalization() {
        let artifact = artifact();
        let changes = change_set(vec![node("a", Some("a"))], vec![], &[]);
        let request = vectorless_digest(&artifact, &changes).unwrap();
        let id = changes.nodes[0].core.id.clone();
        let plus = write(id.clone(), vec![0.0]);
        let minus = write(id.clone(), vec![-0.0]);
        assert_eq!(
            write_digest(&request, &[plus], 1, b"seed").unwrap(),
            write_digest(&request, &[minus], 1, b"seed").unwrap()
        );
        let adjacent = write(id.clone(), vec![f32::from_bits(1.0_f32.to_bits() + 1)]);
        assert_ne!(
            write_digest(&request, &[write(id.clone(), vec![1.0])], 1, b"seed").unwrap(),
            write_digest(&request, &[adjacent], 1, b"seed").unwrap()
        );
        for value in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY] {
            assert!(matches!(
                write_digest(&request, &[write(id.clone(), vec![value])], 1, b"seed"),
                Err(CanonicalDigestError::NonFiniteFloat { .. })
            ));
        }
    }

    #[test]
    fn provider_nondeterminism_changes_only_write_identity_and_seed_is_bound() {
        let artifact = artifact();
        let changes = change_set(vec![node("a", Some("a"))], vec![], &[]);
        let request = vectorless_digest(&artifact, &changes).unwrap();
        let id = changes.nodes[0].core.id.clone();
        let first =
            write_digest(&request, &[write(id.clone(), vec![0.1, 0.2])], 1, b"seed-a").unwrap();
        let second = write_digest(&request, &[write(id, vec![0.3, 0.4])], 1, b"seed-a").unwrap();
        assert_ne!(first, second);
        assert_ne!(
            first,
            write_digest(
                &request,
                &[write(changes.nodes[0].core.id.clone(), vec![0.1, 0.2])],
                1,
                b"seed-b"
            )
            .unwrap()
        );
        assert_ne!(
            first,
            write_digest(
                &request,
                &[EmbeddingWrite {
                    node_id: changes.nodes[0].core.id.clone(),
                    facet: EmbeddingFacet::Content,
                    expected_version_start: Snapshot::new(1),
                    expected_content_fingerprint: HashHex::parse("0123456789abcdef").unwrap(),
                    outcome: EmbeddingOutcome::RejectedOverCap,
                }],
                1,
                b"seed-a",
            )
            .unwrap()
        );
    }

    #[test]
    fn request_metadata_and_vectorless_count_are_bound() {
        let artifact = artifact();
        let changes = change_set(vec![node("a", Some("a"))], vec![], &[]);
        let digest = |base, candidate, nodes_seen| {
            request_digest(RequestDigestInput {
                artifact: &artifact,
                expected_base: base,
                candidate,
                publication_mapping: None,
                changes: &changes,
                geometry_effects: &[],
                retained_nodes: &[],
                authoritative_outbound_sources: &[],
                retained_summary_invalidations: &[],
                embedding: EmbeddingRequest::Vectorless { nodes_seen },
            })
            .unwrap()
        };
        let baseline = digest(Some(Snapshot::new(0)), Snapshot::new(1), 1);
        assert_ne!(
            baseline,
            digest(Some(Snapshot::new(2)), Snapshot::new(1), 1)
        );
        assert_ne!(baseline, digest(None, Snapshot::new(1), 1));
        assert_ne!(
            baseline,
            digest(Some(Snapshot::new(0)), Snapshot::new(2), 1)
        );
        assert_ne!(
            baseline,
            digest(Some(Snapshot::new(0)), Snapshot::new(1), 2)
        );
    }

    #[test]
    fn configured_request_binds_exact_runtime_and_prepared_text() {
        let artifact = artifact();
        let changes = change_set(vec![node("a", Some("exact text"))], vec![], &[]);
        let EmbeddingPlan::Ready(plan) = plan_content_embeddings(
            EmbeddingCapability::Configured {
                dim: NonZeroU32::new(2).unwrap(),
            },
            &changes.scope,
            &EmbeddingUnits::default(),
            &changes.nodes,
        )
        .unwrap() else {
            panic!("configured plan");
        };
        let prepared =
            resolve_embedding_inputs(plan, |_| panic!("direct content needs no read")).unwrap();
        let runtime = ContentEmbeddingRuntime::new(
            never_dialled_embedder(),
            GuardConfig {
                max_input_tokens: 8192,
                margin: 32,
                batch: crate::testing::one_request_limits(),
                flow: crate::testing::shipped_flow(),
            },
            TokenCounter::resolve(CL100K_BASE).unwrap(),
            "provider/model",
            NonZeroU32::new(2).unwrap(),
            FallbackPolicy::Reject,
        )
        .unwrap();
        let digest = request_digest(RequestDigestInput {
            artifact: &artifact,
            expected_base: None,
            candidate: Snapshot::new(1),
            publication_mapping: None,
            changes: &changes,
            geometry_effects: &[],
            retained_nodes: &[],
            authoritative_outbound_sources: &[],
            retained_summary_invalidations: &[],
            embedding: EmbeddingRequest::Configured {
                runtime: &runtime,
                prepared: &prepared,
            },
        })
        .unwrap();

        let changed = change_set(vec![node("a", Some("exact text!"))], vec![], &[]);
        let EmbeddingPlan::Ready(changed_plan) = plan_content_embeddings(
            EmbeddingCapability::Configured {
                dim: NonZeroU32::new(2).unwrap(),
            },
            &changed.scope,
            &EmbeddingUnits::default(),
            &changed.nodes,
        )
        .unwrap() else {
            panic!("configured plan");
        };
        let changed_prepared =
            resolve_embedding_inputs(changed_plan, |_| panic!("direct content needs no read"))
                .unwrap();
        assert_ne!(
            digest,
            request_digest(RequestDigestInput {
                artifact: &artifact,
                expected_base: None,
                candidate: Snapshot::new(1),
                publication_mapping: None,
                changes: &changed,
                geometry_effects: &[],
                retained_nodes: &[],
                authoritative_outbound_sources: &[],
                retained_summary_invalidations: &[],
                embedding: EmbeddingRequest::Configured {
                    runtime: &runtime,
                    prepared: &changed_prepared,
                },
            })
            .unwrap()
        );
    }

    /// A located span that resolves to whitespace is omitted as `NoContent`
    /// after the plan counted it eligible. The checkpoint must still bind that
    /// batch, or every ingest holding one such span refuses before writing.
    #[test]
    fn a_blank_located_span_still_binds_the_configured_request() {
        use bage::hashing::{XxHasher, raw_hash};
        use bage::region::hash_region;

        let bytes = b"fn a() {}\n    \n";
        let hash = |value: String| HashHex::parse(value).unwrap();
        let located = |name: &str, start: usize, end: usize| {
            let mut node = node(name, None);
            node.core.locator = Some(Locator {
                file_path: Utf8PathBuf::from("src/lib.rs"),
                start_byte: start as u64,
                end_byte: end as u64,
                start_line: 1,
                start_col: 0,
                end_line: 1,
                end_col: 0,
                region_hash: hash(hash_region(bytes, start, end)),
                file_raw_hash: hash(raw_hash(&XxHasher, bytes)),
                file_norm_hash: hash(raw_hash(&XxHasher, bytes)),
            });
            node
        };
        let changes = change_set(
            vec![located("a", 0, 9), located("blank", 10, 14)],
            vec![],
            &["src/lib.rs"],
        );
        let EmbeddingPlan::Ready(plan) = plan_content_embeddings(
            EmbeddingCapability::Configured {
                dim: NonZeroU32::new(2).unwrap(),
            },
            &changes.scope,
            &EmbeddingUnits::default(),
            &changes.nodes,
        )
        .unwrap() else {
            panic!("configured plan");
        };
        let prepared = resolve_embedding_inputs(plan, |_| Ok(bytes.to_vec())).unwrap();
        assert_eq!(
            prepared.inputs().len(),
            1,
            "precondition: one span has text"
        );
        assert_eq!(
            prepared.report().ineligible()[0].reason(),
            EmbeddingIneligibleReason::NoContent,
            "precondition: the blank span is omitted as no content"
        );
        let runtime = ContentEmbeddingRuntime::new(
            never_dialled_embedder(),
            GuardConfig {
                max_input_tokens: 8192,
                margin: 32,
                batch: crate::testing::one_request_limits(),
                flow: crate::testing::shipped_flow(),
            },
            TokenCounter::resolve(CL100K_BASE).unwrap(),
            "provider/model",
            NonZeroU32::new(2).unwrap(),
            FallbackPolicy::Reject,
        )
        .unwrap();
        request_digest(RequestDigestInput {
            artifact: &artifact(),
            expected_base: None,
            candidate: Snapshot::new(1),
            publication_mapping: None,
            changes: &changes,
            geometry_effects: &[],
            retained_nodes: &[],
            authoritative_outbound_sources: &[],
            retained_summary_invalidations: &[],
            embedding: EmbeddingRequest::Configured {
                runtime: &runtime,
                prepared: &prepared,
            },
        })
        .expect("a blank span is a typed omission, not a broken partition");
    }
}
