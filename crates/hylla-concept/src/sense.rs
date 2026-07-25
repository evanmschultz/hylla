//! Exact, graph-native concept-sense identity primitives (DL-116).
//!
//! A sense is identified by its exact corpus [`NodeId`]. The human-facing
//! [`ConceptSlug`] is a label/path key, not semantic identity: multiple live
//! senses may legitimately share it.

use std::fmt;

use hylla_model::{Node, NodeId, NodeIdBuilder, Scope, corpus_concept_namespace};
use serde::{Deserialize, Serialize};
use smol_str::SmolStr;
use thiserror::Error;
use uuid::{Uuid, Variant, Version};

use crate::ConceptSlug;

const SENSE_SEGMENT: &str = "sense";

/// Errors constructing exact concept-sense identities and mint keys.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ConceptSenseIdError {
    /// The node id is not a child of the reserved corpus-concept namespace.
    #[error("concept sense id {actual} must be under the reserved namespace {expected_prefix}/")]
    OutsideCorpusConceptNamespace {
        /// The rejected node id.
        actual: NodeId,
        /// The required namespace, without its trailing slash.
        expected_prefix: SmolStr,
    },
    /// The id is in the corpus-concept namespace but is neither a
    /// grandfathered nonempty one-segment id nor a canonical opaque sense id.
    #[error(
        "malformed concept sense id {actual}: expected `<one-segment-legacy-id>` or \
         `sense/<lowercase-uuid-v4-simple>`"
    )]
    MalformedShape {
        /// The rejected node id.
        actual: NodeId,
    },
    /// Opaque homonym minting accepts UUIDv4 keys only.
    #[error("concept sense mint key {mint_key} must be UUIDv4")]
    MintKeyNotV4 {
        /// The rejected caller-supplied key.
        mint_key: Uuid,
    },
}

/// The authoritative identity of one concept sense.
///
/// Validation permits both grandfathered
/// `__corpus__@concepts/<slug>` ids and opaque
/// `__corpus__@concepts/sense/<uuid-v4-simple>` ids, while rejecting ids from
/// every other graph namespace.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(try_from = "NodeId", into = "NodeId")]
pub struct ConceptSenseId(NodeId);

impl ConceptSenseId {
    /// Validates an exact graph node id as a concept-sense identity.
    pub fn new(node_id: NodeId) -> Result<Self, ConceptSenseIdError> {
        let namespace = corpus_concept_namespace().to_string();
        let required_prefix = format!("{namespace}/");
        let Some(relative) = node_id.as_str().strip_prefix(&required_prefix) else {
            return Err(ConceptSenseIdError::OutsideCorpusConceptNamespace {
                actual: node_id,
                expected_prefix: SmolStr::from(namespace),
            });
        };

        let legacy = !relative.is_empty() && !relative.contains('/');
        let opaque = relative
            .strip_prefix("sense/")
            .is_some_and(is_canonical_v4_simple);
        if !legacy && !opaque {
            return Err(ConceptSenseIdError::MalformedShape { actual: node_id });
        }
        Ok(Self(node_id))
    }

    /// Constructs the grandfathered exact id for a slug.
    ///
    /// This is the compatibility identity for pre-CS1 concepts. Additional
    /// homonyms must use [`Self::from_mint_key`] instead.
    pub(crate) fn legacy(slug: &ConceptSlug) -> Result<Self, ConceptSenseIdError> {
        let node_id = legacy_node_id(slug);
        let segment = slug.as_str();
        if segment.is_empty() || segment.contains('/') {
            return Err(ConceptSenseIdError::MalformedShape { actual: node_id });
        }
        Ok(Self(node_id))
    }

    /// Constructs an opaque, retry-safe sense id from a caller-stable UUIDv4
    /// mint key.
    ///
    /// Reusing a key converges on the same exact id; different keys produce
    /// different identities. The key is never derived from mutable concept
    /// content.
    pub fn from_mint_key(mint_key: Uuid) -> Result<Self, ConceptSenseIdError> {
        if !is_uuid_v4(mint_key) {
            return Err(ConceptSenseIdError::MintKeyNotV4 { mint_key });
        }
        Ok(Self(
            NodeIdBuilder::new(&corpus_concept_namespace())
                .segment(SENSE_SEGMENT)
                .segment(mint_key.simple().to_string())
                .build(),
        ))
    }

    /// Borrows the exact graph node id.
    #[must_use]
    pub fn as_node_id(&self) -> &NodeId {
        &self.0
    }

    /// Borrows the exact string representation.
    #[must_use]
    pub fn as_str(&self) -> &str {
        self.0.as_str()
    }

    /// Consumes this wrapper and returns the exact graph node id.
    #[must_use]
    pub fn into_node_id(self) -> NodeId {
        self.0
    }
}

impl TryFrom<NodeId> for ConceptSenseId {
    type Error = ConceptSenseIdError;

    fn try_from(value: NodeId) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<ConceptSenseId> for NodeId {
    fn from(value: ConceptSenseId) -> Self {
        value.0
    }
}

impl AsRef<NodeId> for ConceptSenseId {
    fn as_ref(&self) -> &NodeId {
        self.as_node_id()
    }
}

impl fmt::Display for ConceptSenseId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}

/// Errors validating a persisted graph node as a live concept-sense source.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ConceptSenseRefError {
    /// Concept senses are corpus-scoped.
    #[error("concept sense node {node_id} must have corpus scope")]
    ScopeMismatch {
        /// The rejected node id.
        node_id: NodeId,
    },
    /// Only live `concept.Concept` rows can originate exact operations.
    #[error("concept sense node {node_id} has kind {actual_kind}, expected concept.Concept")]
    KindMismatch {
        /// The rejected node id.
        node_id: NodeId,
        /// The persisted non-concept kind.
        actual_kind: SmolStr,
    },
    /// A concept's immutable slug/name must be one nonempty path segment.
    #[error("concept sense node {node_id} has invalid one-segment name {name}")]
    InvalidName {
        /// The rejected node id.
        node_id: NodeId,
        /// The empty or slash-containing persisted name.
        name: SmolStr,
    },
    /// Grandfathered one-segment ids must still agree byte-for-byte with the
    /// persisted immutable name.
    #[error(
        "legacy concept sense id segment {id_segment} does not match persisted name {name} on {node_id}"
    )]
    LegacyNameMismatch {
        /// The rejected node id.
        node_id: NodeId,
        /// The exact grandfathered id segment.
        id_segment: SmolStr,
        /// The immutable persisted name.
        name: SmolStr,
    },
    /// Closed history cannot be used as a live alias source.
    #[error("concept sense node {node_id} is not live")]
    NotLive {
        /// The rejected historical node id.
        node_id: NodeId,
    },
    /// The persisted node id is not a valid exact concept-sense shape.
    #[error(transparent)]
    InvalidIdentity(#[from] ConceptSenseIdError),
}

/// An immutable reference validated from one live persisted concept node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConceptSenseRef {
    sense_id: ConceptSenseId,
    slug: ConceptSlug,
}

impl ConceptSenseRef {
    /// Validates a live corpus `concept.Concept` node as an exact sense source.
    pub fn from_node(node: &Node) -> Result<Self, ConceptSenseRefError> {
        let node_id = node.core.id.clone();
        if node.core.scope != Scope::Corpus {
            return Err(ConceptSenseRefError::ScopeMismatch { node_id });
        }
        if node.core.kind.as_str() != "concept.Concept" {
            return Err(ConceptSenseRefError::KindMismatch {
                node_id,
                actual_kind: node.core.kind.clone(),
            });
        }
        let sense_id = ConceptSenseId::new(node.core.id.clone())?;
        if node.core.name.is_empty() || node.core.name.contains('/') {
            return Err(ConceptSenseRefError::InvalidName {
                node_id,
                name: node.core.name.clone(),
            });
        }
        if !node.version.is_open() {
            return Err(ConceptSenseRefError::NotLive { node_id });
        }

        let relative = sense_id
            .as_str()
            .strip_prefix(&format!("{}/", corpus_concept_namespace()))
            .expect("ConceptSenseId namespace validation");
        if !relative.contains('/') && relative != node.core.name.as_str() {
            return Err(ConceptSenseRefError::LegacyNameMismatch {
                node_id,
                id_segment: SmolStr::from(relative),
                name: node.core.name.clone(),
            });
        }

        Ok(Self {
            sense_id,
            slug: ConceptSlug::from_raw(node.core.name.clone()),
        })
    }

    /// Borrows the authoritative exact identity.
    #[must_use]
    pub fn sense_id(&self) -> &ConceptSenseId {
        &self.sense_id
    }

    /// Borrows the immutable persisted slug/name.
    #[must_use]
    pub fn slug(&self) -> &ConceptSlug {
        &self.slug
    }
}

/// A validated caller-stable key for minting one explicit additional sense.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "Uuid", into = "Uuid")]
pub struct SenseMintKey(Uuid);

impl SenseMintKey {
    /// Accepts only UUIDv4 keys.
    pub fn new(value: Uuid) -> Result<Self, ConceptSenseIdError> {
        if !is_uuid_v4(value) {
            return Err(ConceptSenseIdError::MintKeyNotV4 { mint_key: value });
        }
        Ok(Self(value))
    }

    /// Returns the validated UUIDv4 key.
    #[must_use]
    pub fn into_uuid(self) -> Uuid {
        self.0
    }
}

impl TryFrom<Uuid> for SenseMintKey {
    type Error = ConceptSenseIdError;

    fn try_from(value: Uuid) -> Result<Self, Self::Error> {
        Self::new(value)
    }
}

impl From<SenseMintKey> for Uuid {
    fn from(value: SenseMintKey) -> Self {
        value.0
    }
}

fn is_uuid_v4(value: Uuid) -> bool {
    value.get_variant() == Variant::RFC4122 && value.get_version() == Some(Version::Random)
}

fn is_canonical_v4_simple(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        && Uuid::parse_str(value).is_ok_and(is_uuid_v4)
}

fn legacy_node_id(slug: &ConceptSlug) -> NodeId {
    NodeIdBuilder::new(&corpus_concept_namespace())
        .segment(slug.as_str())
        .build()
}

/// Caller intent for resolving or creating a concept sense.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", tag = "mode", content = "value")]
pub enum SenseSelection {
    /// Backward-compatible slug lookup: zero may initialize the legacy id,
    /// one converges, and many is ambiguous.
    Auto,
    /// Select one exact live concept or a valid single-hop alias target.
    Exact(ConceptSenseId),
    /// Explicitly mint or converge on the opaque id derived from this key.
    New(SenseMintKey),
}

impl SenseSelection {
    /// Builds an explicit-new selection, rejecting non-v4 keys immediately.
    pub fn new(mint_key: Uuid) -> Result<Self, ConceptSenseIdError> {
        SenseMintKey::new(mint_key).map(Self::New)
    }
}

/// One deterministic ambiguity candidate returned by slug lookup.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct ConceptSenseCandidate {
    /// The candidate's authoritative graph identity.
    pub sense_id: ConceptSenseId,
    /// The immutable human/path label stored in `NodeCore.name`.
    pub slug: ConceptSlug,
    /// The grounded summary used to disambiguate equal-slug senses.
    pub summary: SmolStr,
}

/// Corruption detected while classifying a complete slug-resolution result.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ConceptSenseMatchError {
    /// One exact graph identity appeared with conflicting persisted metadata.
    #[error("concept sense {sense_id} appeared with divergent slug or summary")]
    DivergentDuplicate {
        /// The exact identity whose records disagreed.
        sense_id: ConceptSenseId,
    },
}

/// A deterministically ordered ambiguity set with at least two candidates.
///
/// The field is private so `Many` cannot be constructed with zero or one
/// candidate. This response-only shape is serializable but deliberately not
/// deserializable; storage-backed resolution constructs it through the
/// invariant-checking [`ConceptSenseMatches::from_candidates`] path.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(transparent)]
pub struct AmbiguousConceptSenses {
    candidates: Vec<ConceptSenseCandidate>,
}

impl AmbiguousConceptSenses {
    /// Borrows the deterministically ordered candidates.
    #[must_use]
    pub fn as_slice(&self) -> &[ConceptSenseCandidate] {
        &self.candidates
    }

    /// Consumes the wrapper and returns its ordered candidates.
    #[must_use]
    pub fn into_vec(self) -> Vec<ConceptSenseCandidate> {
        self.candidates
    }
}

/// Complete typed result of resolving all distinct live candidates for a slug.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case", tag = "cardinality", content = "candidates")]
pub enum ConceptSenseMatches {
    /// No live concept or valid alias target matched.
    Zero,
    /// Exactly one distinct canonical sense matched.
    One(ConceptSenseCandidate),
    /// Multiple canonical senses matched; the vector is sorted by exact id,
    /// then slug and summary, and is guaranteed to contain at least two items.
    Many(AmbiguousConceptSenses),
}

impl ConceptSenseMatches {
    /// Classifies a complete candidate set after deterministic ordering and
    /// removal of byte-identical duplicates. Divergent records carrying the
    /// same exact identity are typed corruption, never an ambiguity guess.
    pub fn from_candidates(
        mut candidates: Vec<ConceptSenseCandidate>,
    ) -> Result<Self, ConceptSenseMatchError> {
        candidates.sort();
        let mut distinct: Vec<ConceptSenseCandidate> = Vec::with_capacity(candidates.len());
        for candidate in candidates {
            if let Some(previous) = distinct.last()
                && previous.sense_id == candidate.sense_id
            {
                if previous == &candidate {
                    continue;
                }
                return Err(ConceptSenseMatchError::DivergentDuplicate {
                    sense_id: candidate.sense_id,
                });
            }
            distinct.push(candidate);
        }

        Ok(match distinct.len() {
            0 => Self::Zero,
            1 => Self::One(distinct.pop().expect("length checked")),
            _ => Self::Many(AmbiguousConceptSenses {
                candidates: distinct,
            }),
        })
    }

    /// Borrows all candidates as one deterministic slice.
    #[must_use]
    pub fn candidates(&self) -> &[ConceptSenseCandidate] {
        match self {
            Self::Zero => &[],
            Self::One(candidate) => std::slice::from_ref(candidate),
            Self::Many(candidates) => candidates.as_slice(),
        }
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, NodeCore, NodeIdBuilder, Snapshot, SnapshotWindow};
    use pretty_assertions::assert_eq;

    use super::*;

    fn uuid_v4(text: &str) -> Uuid {
        Uuid::parse_str(text).expect("valid UUID")
    }

    fn candidate(key: &str, summary: &str) -> ConceptSenseCandidate {
        ConceptSenseCandidate {
            sense_id: ConceptSenseId::from_mint_key(uuid_v4(key)).unwrap(),
            slug: ConceptSlug::derive("Closure"),
            summary: SmolStr::from(summary),
        }
    }

    fn concept_id(relative: &str) -> NodeId {
        NodeIdBuilder::new(&corpus_concept_namespace())
            .segment(relative)
            .build()
    }

    fn concept_node(id: NodeId, name: &str) -> Node {
        Node {
            core: NodeCore {
                id,
                scope: Scope::Corpus,
                kind: SmolStr::from("concept.Concept"),
                name: SmolStr::from(name),
                locator: None,
                content: Some("grounded summary".to_owned()),
                veracity: None,
                embedding_rejected: false,
            },
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    #[test]
    fn exact_identity_accepts_only_children_of_corpus_concepts() {
        let valid = concept_id("binary-search");
        assert_eq!(
            ConceptSenseId::new(valid.clone()).unwrap().as_node_id(),
            &valid
        );

        let artifact = ArtifactRef::new("github.com/me/repo", "main").unwrap();
        let outside = NodeIdBuilder::new(&artifact)
            .segment("binary-search")
            .build();
        assert!(matches!(
            ConceptSenseId::new(outside),
            Err(ConceptSenseIdError::OutsideCorpusConceptNamespace { .. })
        ));
        assert!(matches!(
            ConceptSenseId::new(NodeIdBuilder::new(&corpus_concept_namespace()).build()),
            Err(ConceptSenseIdError::OutsideCorpusConceptNamespace { .. })
        ));
    }

    #[test]
    fn exact_identity_rejects_marker_extra_malformed_and_non_v4_shapes() {
        let v4 = "550e8400e29b41d4a716446655440000";
        let v1 = "67e5504410b111f09a8a0242ac120002";
        for malformed in [
            "sense/",
            "sense/not-a-uuid",
            "sense/550E8400E29B41D4A716446655440000",
            "sense/550e8400e29b41d4a716446655440000/extra",
            "binary-search/extra",
            "",
        ] {
            assert!(
                matches!(
                    ConceptSenseId::new(concept_id(malformed)),
                    Err(ConceptSenseIdError::MalformedShape { .. })
                ),
                "{malformed:?} must be rejected"
            );
        }
        assert!(matches!(
            ConceptSenseId::new(concept_id(&format!("sense/{v1}"))),
            Err(ConceptSenseIdError::MalformedShape { .. })
        ));
        assert_eq!(
            ConceptSenseId::new(concept_id(&format!("sense/{v4}")))
                .unwrap()
                .as_str(),
            format!("__corpus__@concepts/sense/{v4}")
        );
        assert_eq!(
            ConceptSenseId::new(concept_id("sense")).unwrap().as_str(),
            "__corpus__@concepts/sense"
        );
    }

    #[test]
    fn legacy_constructor_is_crate_private_fallible_and_preserves_bytes() {
        let slug = ConceptSlug::derive("Binary Search");
        assert_eq!(
            ConceptSenseId::legacy(&slug).unwrap().as_str(),
            "__corpus__@concepts/binary-search"
        );
        for invalid in [
            ConceptSlug::from_raw(""),
            ConceptSlug::from_raw("binary/search"),
            ConceptSlug::from_raw("sense/550e8400e29b41d4a716446655440000"),
        ] {
            assert!(matches!(
                ConceptSenseId::legacy(&invalid),
                Err(ConceptSenseIdError::MalformedShape { .. })
            ));
        }
        assert_eq!(
            ConceptSenseId::legacy(&ConceptSlug::from_raw("sense"))
                .unwrap()
                .as_str(),
            "__corpus__@concepts/sense"
        );

        let unicode = ConceptSlug::derive("İ");
        assert_eq!(unicode.as_str(), "i\u{307}");
        assert_eq!(
            ConceptSenseId::legacy(&unicode).unwrap().as_str(),
            "__corpus__@concepts/i\u{307}"
        );
        assert_eq!(
            ConceptSenseId::new(concept_id("Binary-Search"))
                .unwrap()
                .as_str(),
            "__corpus__@concepts/Binary-Search"
        );
    }

    #[test]
    fn live_sense_ref_rejects_legacy_name_mismatch_and_closed_history() {
        let mismatched = concept_node(concept_id("binary-search"), "different-name");
        assert!(matches!(
            ConceptSenseRef::from_node(&mismatched),
            Err(ConceptSenseRefError::LegacyNameMismatch { .. })
        ));

        let mut closed = concept_node(concept_id("binary-search"), "binary-search");
        closed.version = closed.version.close(Snapshot::new(2)).unwrap();
        assert!(matches!(
            ConceptSenseRef::from_node(&closed),
            Err(ConceptSenseRefError::NotLive { .. })
        ));

        let slash_name = concept_node(concept_id("binary-search"), "binary/search");
        assert!(matches!(
            ConceptSenseRef::from_node(&slash_name),
            Err(ConceptSenseRefError::InvalidName { .. })
        ));
    }

    #[test]
    fn stable_uuid_v4_mint_key_builds_retry_safe_opaque_id() {
        let key = uuid_v4("550e8400-e29b-41d4-a716-446655440000");
        let first = ConceptSenseId::from_mint_key(key).unwrap();
        let retry = ConceptSenseId::from_mint_key(key).unwrap();
        assert_eq!(first, retry);
        assert_eq!(
            first.as_str(),
            "__corpus__@concepts/sense/550e8400e29b41d4a716446655440000"
        );
    }

    #[test]
    fn non_v4_mint_keys_are_rejected() {
        let v1 = uuid_v4("67e55044-10b1-11f0-9a8a-0242ac120002");
        assert!(matches!(
            SenseSelection::new(v1),
            Err(ConceptSenseIdError::MintKeyNotV4 { mint_key }) if mint_key == v1
        ));

        let non_rfc_variant = uuid_v4("00000000-0000-4000-0000-000000000001");
        assert!(matches!(
            ConceptSenseId::from_mint_key(non_rfc_variant),
            Err(ConceptSenseIdError::MintKeyNotV4 { mint_key })
                if mint_key == non_rfc_variant
        ));
    }

    #[test]
    fn candidates_are_classified_and_sorted_by_exact_identity() {
        assert_eq!(
            ConceptSenseMatches::from_candidates(Vec::new()).unwrap(),
            ConceptSenseMatches::Zero
        );

        let a = candidate("00000000-0000-4000-8000-000000000001", "lexical closure");
        let b = candidate(
            "00000000-0000-4000-8000-000000000002",
            "topological closure",
        );
        assert_eq!(
            ConceptSenseMatches::from_candidates(vec![a.clone()]).unwrap(),
            ConceptSenseMatches::One(a.clone())
        );
        let many =
            ConceptSenseMatches::from_candidates(vec![b.clone(), a.clone(), a.clone()]).unwrap();
        assert_eq!(many.candidates(), &[a, b]);
        assert!(matches!(many, ConceptSenseMatches::Many(_)));
    }

    #[test]
    fn divergent_records_for_one_exact_id_are_typed_corruption() {
        let a = candidate("00000000-0000-4000-8000-000000000001", "lexical closure");
        let mut divergent = a.clone();
        divergent.summary = SmolStr::from("a conflicting persisted summary");
        assert_eq!(
            ConceptSenseMatches::from_candidates(vec![a.clone(), divergent]),
            Err(ConceptSenseMatchError::DivergentDuplicate {
                sense_id: a.sense_id
            })
        );
    }
}
