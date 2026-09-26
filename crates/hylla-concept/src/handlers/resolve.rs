//! Storage-backed exact concept-sense resolution (DL-116).

use std::collections::HashMap;
use std::collections::hash_map::Entry;

use futures::TryStreamExt;
use hylla_model::{
    Edge, EdgeFamily, EdgeQuery, Node, NodeId, NodeQuery, Scope, Snapshot, SnapshotPredicate,
};
use hylla_storage::{Storage, StorageError};
use smol_str::SmolStr;
use thiserror::Error;

use crate::{
    AmbiguousConceptSenses, ConceptSenseCandidate, ConceptSenseId, ConceptSenseIdError,
    ConceptSenseMatchError, ConceptSenseMatches, ConceptSenseRef, ConceptSenseRefError,
    ConceptSlug,
};

const CONCEPT_KIND: &str = "concept.Concept";
const ALIAS_KIND: &str = "concept.ConceptAlias";
const ALIAS_OF: &str = "alias-of";
const CORPUS_PREFIX: &str = "__corpus__@concepts/";

/// Complete slug-resolution outcome. No variant guesses among multiple senses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ResolveSlugResult {
    /// Nothing live or retired exists; callers may initialize this legacy id.
    Missing {
        /// Requested immutable human key.
        slug: ConceptSlug,
        /// Grandfathered id available for initialization.
        legacy_id: ConceptSenseId,
    },
    /// Exactly one canonical live sense resolved.
    Unique(ConceptSenseCandidate),
    /// Multiple canonical live senses resolved in deterministic exact-id order.
    Ambiguous(AmbiguousConceptSenses),
    /// No live match exists, but the grandfathered id has physical history.
    Retired {
        /// Requested immutable human key.
        slug: ConceptSlug,
        /// Retired grandfathered exact id.
        sense_id: ConceptSenseId,
    },
}

/// Fail-loud registry corruption encountered during sense resolution.
#[derive(Debug, Error)]
pub enum ResolveSenseError {
    /// Storage read failed.
    #[error(transparent)]
    Storage(#[from] StorageError),
    /// Persisted concept node failed exact live-reference validation.
    #[error(transparent)]
    SenseRef(#[from] ConceptSenseRefError),
    /// Persisted exact identity was malformed.
    #[error(transparent)]
    SenseId(#[from] ConceptSenseIdError),
    /// Duplicate rows for one exact identity disagreed.
    #[error(transparent)]
    CandidateCorruption(#[from] ConceptSenseMatchError),
    /// HEAD exposed more than one open row for one exact identity.
    #[error("multiple live concept registry rows share exact identity {node_id}")]
    DuplicateLiveNode {
        /// Duplicated exact identity.
        node_id: NodeId,
    },
    /// A separately fetched alias target disagreed with an already loaded row.
    #[error("fetched alias target {node_id} disagrees with the live registry row")]
    DivergentFetchedTarget {
        /// Conflicting exact identity.
        node_id: NodeId,
    },
    /// Exact selection found no live node.
    #[error("exact concept sense {sense_id} is not live")]
    ExactNotLive {
        /// Requested exact identity.
        sense_id: ConceptSenseId,
    },
    /// Alias must have exactly one live corpus `alias-of` edge.
    #[error("concept alias {alias_id} has {actual} live alias-of edges, expected exactly one")]
    AliasEdgeCardinality {
        /// Alias source.
        alias_id: ConceptSenseId,
        /// Observed live edge count.
        actual: usize,
    },
    /// `alias-of` is valid only in the dependency edge family.
    #[error("concept alias {alias_id} has alias-of edge in wrong family {actual:?}")]
    AliasWrongFamily {
        /// Alias source.
        alias_id: ConceptSenseId,
        /// Invalid physical edge family.
        actual: EdgeFamily,
    },
    /// Alias content encoded an exact target that disagreed with its edge.
    #[error(
        "concept alias {alias_id} content target {content} disagrees with edge target {edge_target}"
    )]
    AliasTargetMismatch {
        /// Alias source.
        alias_id: ConceptSenseId,
        /// Exact-looking content.
        content: String,
        /// Authoritative edge target.
        edge_target: NodeId,
    },
    /// Alias had no legacy-slug or exact-id content.
    #[error("concept alias {alias_id} has no target content")]
    AliasMissingContent {
        /// Alias source.
        alias_id: ConceptSenseId,
    },
    /// Legacy alias content must exactly name its authoritative target.
    #[error(
        "concept alias {alias_id} legacy content {content:?} does not equal target name {expected_name}"
    )]
    AliasLegacyTargetMismatch {
        /// Alias source.
        alias_id: ConceptSenseId,
        /// Invalid legacy content.
        content: String,
        /// Authoritative target's persisted immutable name.
        expected_name: SmolStr,
    },
    /// Alias immutable name is empty or path-shaped.
    #[error("concept alias {alias_id} has invalid one-segment name {name}")]
    AliasInvalidName {
        /// Alias source.
        alias_id: ConceptSenseId,
        /// Invalid persisted name.
        name: SmolStr,
    },
    /// A grandfathered alias id must agree with its immutable persisted name.
    #[error("legacy concept alias {alias_id} name {name} does not match its id segment")]
    AliasLegacyNameMismatch {
        /// Alias source.
        alias_id: ConceptSenseId,
        /// Mismatched persisted name.
        name: SmolStr,
    },
    /// The authoritative edge target has no live node.
    #[error("concept alias {alias_id} points to dangling target {target}")]
    AliasDangling {
        /// Alias source.
        alias_id: ConceptSenseId,
        /// Missing target.
        target: NodeId,
    },
    /// Single-hop aliases may never target an alias, including themselves.
    #[error("concept alias {alias_id} points to alias target {target}")]
    AliasCycle {
        /// Alias source.
        alias_id: ConceptSenseId,
        /// Alias target.
        target: NodeId,
    },
    /// Alias target exists but is not a concept.
    #[error("concept alias {alias_id} target {target} has non-concept kind {kind}")]
    AliasTargetNotConcept {
        /// Alias source.
        alias_id: ConceptSenseId,
        /// Invalid target.
        target: NodeId,
        /// Persisted target kind.
        kind: SmolStr,
    },
}

/// Resolves every live canonical sense carrying `slug`, without caps or FTS.
pub async fn resolve_slug(
    store: &dyn Storage,
    slug: &ConceptSlug,
) -> Result<ResolveSlugResult, ResolveSenseError> {
    let registry = Registry::load(store).await?;
    match registry.slug_matches(slug)? {
        ConceptSenseMatches::One(candidate) => Ok(ResolveSlugResult::Unique(candidate)),
        ConceptSenseMatches::Many(candidates) => Ok(ResolveSlugResult::Ambiguous(candidates)),
        ConceptSenseMatches::Zero => {
            let legacy_id = ConceptSenseId::legacy(slug)?;
            if has_physical_history(store, legacy_id.as_node_id()).await? {
                Ok(ResolveSlugResult::Retired {
                    slug: slug.clone(),
                    sense_id: legacy_id,
                })
            } else {
                Ok(ResolveSlugResult::Missing {
                    slug: slug.clone(),
                    legacy_id,
                })
            }
        }
    }
}

/// Resolves one exact live Concept or one valid single-hop ConceptAlias.
pub async fn resolve_exact(
    store: &dyn Storage,
    sense_id: &ConceptSenseId,
) -> Result<ConceptSenseCandidate, ResolveSenseError> {
    Registry::load(store).await?.exact(sense_id)
}

/// One HEAD read of the live concept registry, so a batch resolves every
/// member against the same state for the cost of one scan.
pub(crate) struct Registry {
    nodes: HashMap<NodeId, Node>,
    alias_edges: HashMap<NodeId, Vec<Edge>>,
}

impl Registry {
    /// Exact live Concept, or the canonical target of one valid alias.
    pub(crate) fn exact(
        &self,
        sense_id: &ConceptSenseId,
    ) -> Result<ConceptSenseCandidate, ResolveSenseError> {
        let node = self.nodes.get(sense_id.as_node_id()).ok_or_else(|| {
            ResolveSenseError::ExactNotLive {
                sense_id: sense_id.clone(),
            }
        })?;
        self.resolve_node(node)
    }

    /// Every distinct live canonical sense carrying `slug`, never narrowed.
    pub(crate) fn slug_matches(
        &self,
        slug: &ConceptSlug,
    ) -> Result<ConceptSenseMatches, ResolveSenseError> {
        let mut candidates = Vec::new();
        for node in self.nodes.values().filter(|node| {
            node.core.name.as_str() == slug.as_str()
                && matches!(node.core.kind.as_str(), CONCEPT_KIND | ALIAS_KIND)
        }) {
            candidates.push(self.resolve_node(node)?);
        }
        Ok(ConceptSenseMatches::from_candidates(candidates)?)
    }

    pub(crate) async fn load(store: &dyn Storage) -> Result<Self, ResolveSenseError> {
        let mut nodes = HashMap::new();
        let mut node_stream = store.nodes(NodeQuery {
            scope: Some(Scope::Corpus),
            kinds: vec![SmolStr::from(CONCEPT_KIND), SmolStr::from(ALIAS_KIND)],
            ..Default::default()
        });
        while let Some(node) = node_stream.try_next().await? {
            match nodes.entry(node.core.id.clone()) {
                Entry::Vacant(entry) => {
                    entry.insert(node);
                }
                Entry::Occupied(entry) => {
                    return Err(ResolveSenseError::DuplicateLiveNode {
                        node_id: entry.key().clone(),
                    });
                }
            }
        }
        let mut alias_edges: HashMap<NodeId, Vec<Edge>> = HashMap::new();
        for edge in store
            .edges(EdgeQuery {
                scope: Some(Scope::Corpus),
                kinds: vec![SmolStr::from(ALIAS_OF)],
                ..Default::default()
            })
            .try_collect::<Vec<_>>()
            .await?
        {
            alias_edges.entry(edge.from.clone()).or_default().push(edge);
        }
        for target in alias_edges
            .values()
            .flatten()
            .map(|edge| edge.to.clone())
            .collect::<Vec<_>>()
        {
            if nodes.contains_key(&target) {
                continue;
            }
            match store.get_node(&Scope::Corpus, &target).await {
                Ok(node) => match nodes.entry(target) {
                    Entry::Vacant(entry) => {
                        entry.insert(node);
                    }
                    Entry::Occupied(entry) if entry.get() == &node => {}
                    Entry::Occupied(entry) => {
                        return Err(ResolveSenseError::DivergentFetchedTarget {
                            node_id: entry.key().clone(),
                        });
                    }
                },
                Err(StorageError::NodeNotFound { .. }) => {}
                Err(error) => return Err(error.into()),
            }
        }
        Ok(Self { nodes, alias_edges })
    }

    fn resolve_node(&self, node: &Node) -> Result<ConceptSenseCandidate, ResolveSenseError> {
        match node.core.kind.as_str() {
            CONCEPT_KIND => Ok(candidate(node, ConceptSenseRef::from_node(node)?)),
            ALIAS_KIND => self.resolve_alias(node),
            kind => Err(ResolveSenseError::AliasTargetNotConcept {
                alias_id: ConceptSenseId::new(node.core.id.clone())?,
                target: node.core.id.clone(),
                kind: SmolStr::from(kind),
            }),
        }
    }

    fn resolve_alias(&self, alias: &Node) -> Result<ConceptSenseCandidate, ResolveSenseError> {
        let alias_id = ConceptSenseId::new(alias.core.id.clone())?;
        if alias.core.name.is_empty() || alias.core.name.contains('/') {
            return Err(ResolveSenseError::AliasInvalidName {
                alias_id,
                name: alias.core.name.clone(),
            });
        }
        let relative = alias_id
            .as_str()
            .strip_prefix(CORPUS_PREFIX)
            .expect("ConceptSenseId namespace validation");
        if !relative.contains('/') && relative != alias.core.name.as_str() {
            return Err(ResolveSenseError::AliasLegacyNameMismatch {
                alias_id,
                name: alias.core.name.clone(),
            });
        }
        let edges = self
            .alias_edges
            .get(alias_id.as_node_id())
            .map_or(&[][..], Vec::as_slice);
        if edges.len() != 1 {
            return Err(ResolveSenseError::AliasEdgeCardinality {
                alias_id,
                actual: edges.len(),
            });
        }
        let edge = &edges[0];
        if edge.edge_family != EdgeFamily::DependsOn {
            return Err(ResolveSenseError::AliasWrongFamily {
                alias_id,
                actual: edge.edge_family,
            });
        }
        let target = self
            .nodes
            .get(&edge.to)
            .ok_or_else(|| ResolveSenseError::AliasDangling {
                alias_id: alias_id.clone(),
                target: edge.to.clone(),
            })?;
        if target.core.kind.as_str() == ALIAS_KIND {
            return Err(ResolveSenseError::AliasCycle {
                alias_id,
                target: edge.to.clone(),
            });
        }
        if target.core.kind.as_str() != CONCEPT_KIND {
            return Err(ResolveSenseError::AliasTargetNotConcept {
                alias_id,
                target: edge.to.clone(),
                kind: target.core.kind.clone(),
            });
        }
        let reference = ConceptSenseRef::from_node(target)?;
        let content = alias.core.content.as_deref().ok_or_else(|| {
            ResolveSenseError::AliasMissingContent {
                alias_id: alias_id.clone(),
            }
        })?;
        if content.starts_with(CORPUS_PREFIX) {
            if content != edge.to.as_str() {
                return Err(ResolveSenseError::AliasTargetMismatch {
                    alias_id,
                    content: content.to_owned(),
                    edge_target: edge.to.clone(),
                });
            }
        } else if content.is_empty()
            || content.contains('/')
            || content != target.core.name.as_str()
        {
            return Err(ResolveSenseError::AliasLegacyTargetMismatch {
                alias_id,
                content: content.to_owned(),
                expected_name: target.core.name.clone(),
            });
        }
        Ok(candidate(target, reference))
    }
}

fn candidate(node: &Node, reference: ConceptSenseRef) -> ConceptSenseCandidate {
    ConceptSenseCandidate {
        sense_id: reference.sense_id().clone(),
        slug: reference.slug().clone(),
        summary: SmolStr::from(node.core.content.as_deref().unwrap_or_default()),
    }
}

pub(crate) async fn has_physical_history(
    store: &dyn Storage,
    legacy_id: &NodeId,
) -> Result<bool, StorageError> {
    let mut nodes = store.nodes(NodeQuery {
        scope: Some(Scope::Corpus),
        snapshot: Some(SnapshotPredicate::AtOrAfter(Snapshot::new(0))),
        ..Default::default()
    });
    while let Some(node) = nodes.try_next().await? {
        if node.core.id == *legacy_id {
            return Ok(true);
        }
    }
    Ok(false)
}
