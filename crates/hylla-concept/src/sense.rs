//! Exact, graph-native concept-sense identity primitives (DL-116).
//!
//! A sense is identified by its exact corpus [`NodeId`]. The human-facing
//! [`ConceptSlug`] is a label/path key, not semantic identity: multiple live
//! senses may legitimately share it.

use std::fmt;

use hylla_model::{Edge, EdgeFamily, Node, NodeId, NodeIdBuilder, Scope, corpus_concept_namespace};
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

/// Errors validating a persisted graph node as a live concept-alias source.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ConceptAliasRefError {
    /// Concept aliases are corpus-scoped.
    #[error("concept alias node {node_id} must have corpus scope")]
    ScopeMismatch {
        /// The rejected node id.
        node_id: NodeId,
    },
    /// Only live `concept.ConceptAlias` rows can originate alias operations.
    #[error("concept alias node {node_id} has kind {actual_kind}, expected concept.ConceptAlias")]
    KindMismatch {
        /// The rejected node id.
        node_id: NodeId,
        /// The persisted non-alias kind.
        actual_kind: SmolStr,
    },
    /// An alias's immutable slug/name must be one nonempty path segment.
    #[error("concept alias node {node_id} has invalid one-segment name {name}")]
    InvalidName {
        /// The rejected node id.
        node_id: NodeId,
        /// The empty or slash-containing persisted name.
        name: SmolStr,
    },
    /// Grandfathered one-segment ids must agree byte-for-byte with the
    /// persisted immutable name.
    #[error(
        "legacy concept alias id segment {id_segment} does not match persisted name {name} on {node_id}"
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
    #[error("concept alias node {node_id} is not live")]
    NotLive {
        /// The rejected historical node id.
        node_id: NodeId,
    },
    /// A live alias row must carry its exact canonical target in `content`.
    #[error("concept alias node {node_id} is missing its exact canonical target")]
    MissingTarget {
        /// The malformed alias node.
        node_id: NodeId,
    },
    /// The persisted exact target must equal the separately validated target.
    #[error(
        "concept alias node {node_id} targets {content}, expected exact canonical sense {canonical_id}"
    )]
    TargetMismatch {
        /// The malformed alias node.
        node_id: NodeId,
        /// The exact persisted content.
        content: String,
        /// The expected exact canonical target.
        canonical_id: ConceptSenseId,
    },
    /// The live projection edge must be corpus-scoped.
    #[error("concept alias edge {from} -> {to} must have corpus scope")]
    EdgeScopeMismatch {
        /// Persisted source endpoint.
        from: NodeId,
        /// Persisted target endpoint.
        to: NodeId,
    },
    /// Closed edge history cannot support a live alias source.
    #[error("concept alias edge {from} -> {to} is not live")]
    EdgeNotLive {
        /// Persisted source endpoint.
        from: NodeId,
        /// Persisted target endpoint.
        to: NodeId,
    },
    /// The projection edge source must equal the alias node id.
    #[error("concept alias edge source {actual} does not match alias node {expected}")]
    EdgeSourceMismatch {
        /// Persisted source endpoint.
        actual: NodeId,
        /// Expected alias node id.
        expected: NodeId,
    },
    /// The projection edge target must equal the validated canonical id.
    #[error("concept alias edge target {actual} does not match canonical sense {expected}")]
    EdgeTargetMismatch {
        /// Persisted target endpoint.
        actual: NodeId,
        /// Expected canonical id.
        expected: ConceptSenseId,
    },
    /// Alias projections use only the `depends_on` edge family.
    #[error("concept alias edge has family {actual:?}, expected DependsOn")]
    EdgeFamilyMismatch {
        /// Persisted edge family.
        actual: EdgeFamily,
    },
    /// Alias projections use the exact `alias-of` relation kind.
    #[error("concept alias edge has relation {actual:?}, expected alias-of")]
    EdgeRelationMismatch {
        /// Persisted relation kind.
        actual: Option<SmolStr>,
    },
    /// An alias may not redirect to itself.
    #[error("concept alias sense {sense_id} cannot target itself")]
    SelfTarget {
        /// The exact id used as source and target.
        sense_id: ConceptSenseId,
    },
    /// The persisted node id is not a valid exact concept-sense shape.
    #[error(transparent)]
    InvalidIdentity(#[from] ConceptSenseIdError),
}

/// An immutable reference validated from one live persisted concept-alias node.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ConceptAliasRef {
    sense_id: ConceptSenseId,
    slug: ConceptSlug,
    canonical_id: ConceptSenseId,
}

impl ConceptAliasRef {
    /// Validates one live corpus alias node and its live `alias-of` projection
    /// against a validated live canonical concept.
    pub fn from_live_parts(
        node: &Node,
        edge: &Edge,
        canonical: &ConceptSenseRef,
    ) -> Result<Self, ConceptAliasRefError> {
        let node_id = node.core.id.clone();
        if node.core.scope != Scope::Corpus {
            return Err(ConceptAliasRefError::ScopeMismatch { node_id });
        }
        if node.core.kind.as_str() != "concept.ConceptAlias" {
            return Err(ConceptAliasRefError::KindMismatch {
                node_id,
                actual_kind: node.core.kind.clone(),
            });
        }
        let sense_id = ConceptSenseId::new(node.core.id.clone())?;
        if node.core.name.is_empty() || node.core.name.contains('/') {
            return Err(ConceptAliasRefError::InvalidName {
                node_id,
                name: node.core.name.clone(),
            });
        }
        if !node.version.is_open() {
            return Err(ConceptAliasRefError::NotLive { node_id });
        }

        let relative = sense_id
            .as_str()
            .strip_prefix(&format!("{}/", corpus_concept_namespace()))
            .expect("ConceptSenseId namespace validation");
        let source_is_legacy = !relative.contains('/');
        if source_is_legacy && relative != node.core.name.as_str() {
            return Err(ConceptAliasRefError::LegacyNameMismatch {
                node_id,
                id_segment: SmolStr::from(relative),
                name: node.core.name.clone(),
            });
        }
        if &sense_id == canonical.sense_id() {
            return Err(ConceptAliasRefError::SelfTarget { sense_id });
        }
        if edge.scope != Scope::Corpus {
            return Err(ConceptAliasRefError::EdgeScopeMismatch {
                from: edge.from.clone(),
                to: edge.to.clone(),
            });
        }
        if !edge.version.is_open() {
            return Err(ConceptAliasRefError::EdgeNotLive {
                from: edge.from.clone(),
                to: edge.to.clone(),
            });
        }
        if edge.from != node.core.id {
            return Err(ConceptAliasRefError::EdgeSourceMismatch {
                actual: edge.from.clone(),
                expected: node.core.id.clone(),
            });
        }
        if &edge.to != canonical.sense_id().as_node_id() {
            return Err(ConceptAliasRefError::EdgeTargetMismatch {
                actual: edge.to.clone(),
                expected: canonical.sense_id().clone(),
            });
        }
        if edge.edge_family != EdgeFamily::DependsOn {
            return Err(ConceptAliasRefError::EdgeFamilyMismatch {
                actual: edge.edge_family,
            });
        }
        if edge.relation_kind.as_deref() != Some("alias-of") {
            return Err(ConceptAliasRefError::EdgeRelationMismatch {
                actual: edge.relation_kind.clone(),
            });
        }

        let content =
            node.core
                .content
                .as_deref()
                .ok_or_else(|| ConceptAliasRefError::MissingTarget {
                    node_id: node.core.id.clone(),
                })?;
        let canonical_id = canonical.sense_id();
        let legacy_slug_content = source_is_legacy
            && canonical_id
                .as_str()
                .strip_prefix(&format!("{}/", corpus_concept_namespace()))
                .is_some_and(|relative| {
                    !relative.contains('/')
                        && relative == canonical.slug().as_str()
                        && content == canonical.slug().as_str()
                });
        if content != canonical_id.as_str() && !legacy_slug_content {
            return Err(ConceptAliasRefError::TargetMismatch {
                node_id,
                content: content.to_owned(),
                canonical_id: canonical_id.clone(),
            });
        }

        Ok(Self {
            sense_id,
            slug: ConceptSlug::from_raw(node.core.name.clone()),
            canonical_id: canonical_id.clone(),
        })
    }

    /// Borrows the authoritative exact alias identity.
    #[must_use]
    pub fn sense_id(&self) -> &ConceptSenseId {
        &self.sense_id
    }

    /// Borrows the immutable persisted slug/name.
    #[must_use]
    pub fn slug(&self) -> &ConceptSlug {
        &self.slug
    }

    /// Borrows the validated exact canonical target.
    #[must_use]
    pub fn canonical_id(&self) -> &ConceptSenseId {
        &self.canonical_id
    }
}

/// Immutable label material retained while an exact sense changes row kind.
///
/// Private fields ensure it can be created only from a validated live concept
/// or concept-alias reference, never by reconstructing a label from an id.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct ConceptLabelRef {
    sense_id: ConceptSenseId,
    slug: ConceptSlug,
}

impl ConceptLabelRef {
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

impl From<&ConceptSenseRef> for ConceptLabelRef {
    fn from(reference: &ConceptSenseRef) -> Self {
        Self {
            sense_id: reference.sense_id().clone(),
            slug: reference.slug().clone(),
        }
    }
}

impl From<&ConceptAliasRef> for ConceptLabelRef {
    fn from(reference: &ConceptAliasRef) -> Self {
        Self {
            sense_id: reference.sense_id().clone(),
            slug: reference.slug().clone(),
        }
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
    use hylla_model::{
        ArtifactRef, ConfidenceTier, Edge, EdgeFamily, NodeCore, NodeIdBuilder, Snapshot,
        SnapshotWindow,
    };
    use pretty_assertions::assert_eq;

    use super::*;

    mod positions {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/positions/mod.rs"
        ));
    }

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
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            axes: hylla_model::AxisWindows::open(positions::initial()).unwrap(),
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    fn alias_node(id: NodeId, name: &str, content: Option<&str>) -> Node {
        Node {
            core: NodeCore {
                id,
                scope: Scope::Corpus,
                kind: SmolStr::from("concept.ConceptAlias"),
                name: SmolStr::from(name),
                locator: None,
                content: content.map(str::to_owned),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            axes: hylla_model::AxisWindows::open(positions::initial()).unwrap(),
            version: SnapshotWindow::open(Snapshot::new(1)),
            enrichment: None,
        }
    }

    fn alias_edge(from: &NodeId, to: &NodeId) -> Edge {
        Edge {
            from: from.clone(),
            to: to.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(SmolStr::from("alias-of")),
            scope: Scope::Corpus,
            algo_provenance: SmolStr::from("concept-refine@v1"),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            axes: hylla_model::AxisWindows::open(positions::initial()).unwrap(),
            version: SnapshotWindow::open(Snapshot::new(1)),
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
    fn live_alias_ref_validates_full_exact_row_and_retains_only_typed_label() {
        let alias_id =
            ConceptSenseId::from_mint_key(uuid_v4("00000000-0000-4000-8000-000000000001")).unwrap();
        let canonical_id =
            ConceptSenseId::from_mint_key(uuid_v4("00000000-0000-4000-8000-000000000002")).unwrap();
        let canonical_node = concept_node(
            canonical_id.as_node_id().clone(),
            "persisted-canonical-label",
        );
        let canonical = ConceptSenseRef::from_node(&canonical_node).unwrap();
        let node = alias_node(
            alias_id.as_node_id().clone(),
            "persisted-alias-label",
            Some(canonical_id.as_str()),
        );
        let edge = alias_edge(alias_id.as_node_id(), canonical_id.as_node_id());

        let alias = ConceptAliasRef::from_live_parts(&node, &edge, &canonical).unwrap();
        assert_eq!(alias.sense_id(), &alias_id);
        assert_eq!(alias.slug().as_str(), "persisted-alias-label");
        assert_eq!(alias.canonical_id(), &canonical_id);
        assert_eq!(
            ConceptLabelRef::from(&alias),
            ConceptLabelRef {
                sense_id: alias_id,
                slug: ConceptSlug::from_raw("persisted-alias-label"),
            }
        );
        assert_eq!(
            ConceptLabelRef::from(&canonical),
            ConceptLabelRef {
                sense_id: canonical_id,
                slug: ConceptSlug::from_raw("persisted-canonical-label"),
            }
        );
    }

    #[test]
    fn live_alias_ref_accepts_only_the_narrow_legacy_slug_content_compatibility() {
        let legacy_id = ConceptSenseId::new(concept_id("canonical")).unwrap();
        let legacy_node = concept_node(legacy_id.as_node_id().clone(), "canonical");
        let legacy = ConceptSenseRef::from_node(&legacy_node).unwrap();
        let alias_id = ConceptSenseId::new(concept_id("alias")).unwrap();
        let alias = alias_node(
            alias_id.as_node_id().clone(),
            "alias",
            Some(legacy.slug().as_str()),
        );
        let edge = alias_edge(alias_id.as_node_id(), legacy_id.as_node_id());
        assert!(
            ConceptAliasRef::from_live_parts(&alias, &edge, &legacy).is_ok(),
            "grandfathered alias content may carry the matching legacy canonical slug"
        );

        let opaque_alias_id =
            ConceptSenseId::from_mint_key(uuid_v4("00000000-0000-4000-8000-000000000008")).unwrap();
        let opaque_alias = alias_node(
            opaque_alias_id.as_node_id().clone(),
            "arbitrary-opaque-label",
            Some(legacy.slug().as_str()),
        );
        let opaque_alias_edge = alias_edge(opaque_alias_id.as_node_id(), legacy_id.as_node_id());
        assert!(matches!(
            ConceptAliasRef::from_live_parts(&opaque_alias, &opaque_alias_edge, &legacy),
            Err(ConceptAliasRefError::TargetMismatch { .. })
        ));

        let opaque_id =
            ConceptSenseId::from_mint_key(uuid_v4("00000000-0000-4000-8000-000000000003")).unwrap();
        let opaque_node = concept_node(opaque_id.as_node_id().clone(), "canonical");
        let opaque = ConceptSenseRef::from_node(&opaque_node).unwrap();
        let opaque_edge = alias_edge(alias_id.as_node_id(), opaque_id.as_node_id());
        assert!(matches!(
            ConceptAliasRef::from_live_parts(&alias, &opaque_edge, &opaque),
            Err(ConceptAliasRefError::TargetMismatch { .. })
        ));
    }

    #[test]
    fn live_alias_ref_rejects_node_target_and_projection_corruption() {
        let alias_id =
            ConceptSenseId::from_mint_key(uuid_v4("00000000-0000-4000-8000-000000000004")).unwrap();
        let canonical_id =
            ConceptSenseId::from_mint_key(uuid_v4("00000000-0000-4000-8000-000000000005")).unwrap();
        let other_id =
            ConceptSenseId::from_mint_key(uuid_v4("00000000-0000-4000-8000-000000000006")).unwrap();
        let canonical_node = concept_node(canonical_id.as_node_id().clone(), "canonical");
        let canonical = ConceptSenseRef::from_node(&canonical_node).unwrap();
        let valid_node = alias_node(
            alias_id.as_node_id().clone(),
            "persisted-alias",
            Some(canonical_id.as_str()),
        );
        let valid_edge = alias_edge(alias_id.as_node_id(), canonical_id.as_node_id());

        let mut wrong_scope_node = valid_node.clone();
        wrong_scope_node.core.scope =
            Scope::Artifact(ArtifactRef::new("github.com/me/repo", "main").unwrap());
        assert!(matches!(
            ConceptAliasRef::from_live_parts(&wrong_scope_node, &valid_edge, &canonical),
            Err(ConceptAliasRefError::ScopeMismatch { .. })
        ));
        let mut wrong_kind = valid_node.clone();
        wrong_kind.core.kind = SmolStr::from("concept.Concept");
        assert!(matches!(
            ConceptAliasRef::from_live_parts(&wrong_kind, &valid_edge, &canonical),
            Err(ConceptAliasRefError::KindMismatch { .. })
        ));
        let mut invalid_name = valid_node.clone();
        invalid_name.core.name = SmolStr::from("alias/name");
        assert!(matches!(
            ConceptAliasRef::from_live_parts(&invalid_name, &valid_edge, &canonical),
            Err(ConceptAliasRefError::InvalidName { .. })
        ));
        let mut closed_node = valid_node.clone();
        closed_node.version = closed_node.version.close(Snapshot::new(2)).unwrap();
        assert!(matches!(
            ConceptAliasRef::from_live_parts(&closed_node, &valid_edge, &canonical),
            Err(ConceptAliasRefError::NotLive { .. })
        ));
        let legacy_alias_id = ConceptSenseId::new(concept_id("legacy-alias")).unwrap();
        let legacy_alias = alias_node(
            legacy_alias_id.as_node_id().clone(),
            "different-label",
            Some(canonical_id.as_str()),
        );
        let legacy_edge = alias_edge(legacy_alias_id.as_node_id(), canonical_id.as_node_id());
        assert!(matches!(
            ConceptAliasRef::from_live_parts(&legacy_alias, &legacy_edge, &canonical),
            Err(ConceptAliasRefError::LegacyNameMismatch { .. })
        ));

        let missing = alias_node(alias_id.as_node_id().clone(), "persisted-alias", None);
        assert!(matches!(
            ConceptAliasRef::from_live_parts(&missing, &valid_edge, &canonical),
            Err(ConceptAliasRefError::MissingTarget { .. })
        ));
        let mismatched = alias_node(
            alias_id.as_node_id().clone(),
            "persisted-alias",
            Some(other_id.as_str()),
        );
        assert!(matches!(
            ConceptAliasRef::from_live_parts(&mismatched, &valid_edge, &canonical),
            Err(ConceptAliasRefError::TargetMismatch { .. })
        ));

        let mut wrong_source = valid_edge.clone();
        wrong_source.from = other_id.as_node_id().clone();
        assert!(matches!(
            ConceptAliasRef::from_live_parts(&valid_node, &wrong_source, &canonical),
            Err(ConceptAliasRefError::EdgeSourceMismatch { .. })
        ));
        let mut wrong_target = valid_edge.clone();
        wrong_target.to = other_id.as_node_id().clone();
        assert!(matches!(
            ConceptAliasRef::from_live_parts(&valid_node, &wrong_target, &canonical),
            Err(ConceptAliasRefError::EdgeTargetMismatch { .. })
        ));
        let mut wrong_family = valid_edge.clone();
        wrong_family.edge_family = EdgeFamily::Contains;
        assert!(matches!(
            ConceptAliasRef::from_live_parts(&valid_node, &wrong_family, &canonical),
            Err(ConceptAliasRefError::EdgeFamilyMismatch { .. })
        ));
        let mut wrong_relation = valid_edge.clone();
        wrong_relation.relation_kind = Some(SmolStr::from("redirects"));
        assert!(matches!(
            ConceptAliasRef::from_live_parts(&valid_node, &wrong_relation, &canonical),
            Err(ConceptAliasRefError::EdgeRelationMismatch { .. })
        ));
        let mut wrong_scope = valid_edge.clone();
        wrong_scope.scope =
            Scope::Artifact(ArtifactRef::new("github.com/me/repo", "main").unwrap());
        assert!(matches!(
            ConceptAliasRef::from_live_parts(&valid_node, &wrong_scope, &canonical),
            Err(ConceptAliasRefError::EdgeScopeMismatch { .. })
        ));
        let mut closed_edge = valid_edge;
        closed_edge.version = closed_edge.version.close(Snapshot::new(2)).unwrap();
        assert!(matches!(
            ConceptAliasRef::from_live_parts(&valid_node, &closed_edge, &canonical),
            Err(ConceptAliasRefError::EdgeNotLive { .. })
        ));
    }

    #[test]
    fn live_alias_ref_rejects_self_target_before_content_or_edge_use() {
        let sense_id =
            ConceptSenseId::from_mint_key(uuid_v4("00000000-0000-4000-8000-000000000007")).unwrap();
        let canonical_node = concept_node(sense_id.as_node_id().clone(), "canonical");
        let canonical = ConceptSenseRef::from_node(&canonical_node).unwrap();
        let alias = alias_node(sense_id.as_node_id().clone(), "alias", None);
        let edge = alias_edge(sense_id.as_node_id(), sense_id.as_node_id());
        assert_eq!(
            ConceptAliasRef::from_live_parts(&alias, &edge, &canonical),
            Err(ConceptAliasRefError::SelfTarget { sense_id })
        );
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
