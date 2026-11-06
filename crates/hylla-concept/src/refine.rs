//! Pure exact-sense refinement planning (SPEC §4.11.1(2), DL-116).
//!
//! Every endpoint is an authoritative [`ConceptSenseId`]. Human slugs never
//! participate in identity, lookup, fallback, or reconstruction. The context
//! constructor validates already-read live graph facts and normalizes them into
//! ordered collections, so valid input order cannot affect compiled plans.

use std::collections::{BTreeMap, BTreeSet};

use hylla_model::NodeId;
use thiserror::Error;

use crate::{ConceptAliasRef, ConceptLabelRef, ConceptSenseId, ConceptSenseRef};

/// A requested refinement over exact live concept senses.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefineOp {
    /// Merge `from` into surviving canonical `to`.
    Merge {
        /// Exact canonical sense being merged away.
        from: ConceptSenseId,
        /// Exact surviving canonical sense.
        to: ConceptSenseId,
    },
    /// Redistribute existing members of `source` onto exact canonical targets.
    Split {
        /// Exact canonical source sense.
        source: ConceptSenseId,
        /// Existing member node and exact canonical target assignments.
        targets: Vec<(NodeId, ConceptSenseId)>,
    },
    /// Move one existing member between exact canonical senses.
    Repoint {
        /// Existing member node.
        member_id: NodeId,
        /// Exact canonical source sense.
        from: ConceptSenseId,
        /// Exact canonical target sense.
        to: ConceptSenseId,
    },
    /// Retire one exact zero-member canonical sense.
    Prune {
        /// Exact canonical sense to window-close.
        sense_id: ConceptSenseId,
    },
}

/// Deterministically validated live graph facts used by [`RefineOp::compile`].
///
/// State is private: callers cannot bypass construction invariants or introduce
/// order-sensitive vectors after validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RefineContext {
    canonical_senses: BTreeMap<ConceptSenseId, ConceptSenseRef>,
    memberships: BTreeSet<(NodeId, ConceptSenseId)>,
    aliases: BTreeMap<ConceptSenseId, ConceptAliasRef>,
}

impl RefineContext {
    /// Validates and normalizes live canonical senses, exact memberships, and
    /// exact single-hop alias facts.
    ///
    /// Equal human slugs on distinct exact canonical ids are valid. Identity is
    /// never reconstructed from [`ConceptSenseRef::slug`].
    pub fn new(
        canonical_senses: Vec<ConceptSenseRef>,
        memberships: Vec<(NodeId, ConceptSenseId)>,
        aliases: Vec<ConceptAliasRef>,
    ) -> Result<Self, RefineError> {
        let mut canonical_groups = BTreeMap::<ConceptSenseId, Vec<ConceptSenseRef>>::new();
        for reference in canonical_senses {
            canonical_groups
                .entry(reference.sense_id().clone())
                .or_default()
                .push(reference);
        }
        for (sense_id, references) in &canonical_groups {
            let slugs = references
                .iter()
                .map(|reference| reference.slug())
                .collect::<BTreeSet<_>>();
            if slugs.len() > 1 {
                return Err(RefineError::DivergentCanonicalId {
                    sense_id: sense_id.clone(),
                });
            }
            if references.len() > 1 {
                return Err(RefineError::DuplicateCanonicalId {
                    sense_id: sense_id.clone(),
                });
            }
        }
        let canonical_senses = canonical_groups
            .into_iter()
            .map(|(sense_id, mut references)| {
                (
                    sense_id,
                    references.pop().expect("validated canonical reference"),
                )
            })
            .collect::<BTreeMap<_, _>>();

        let mut alias_groups = BTreeMap::<ConceptSenseId, Vec<ConceptAliasRef>>::new();
        for reference in aliases {
            alias_groups
                .entry(reference.sense_id().clone())
                .or_default()
                .push(reference);
        }
        for (alias_id, references) in &alias_groups {
            if references.iter().collect::<BTreeSet<_>>().len() > 1 {
                return Err(RefineError::DivergentAliasSource {
                    alias_id: alias_id.clone(),
                });
            }
            if references.len() > 1 {
                return Err(RefineError::DuplicateAliasSource {
                    alias_id: alias_id.clone(),
                    canonical_id: references
                        .first()
                        .expect("duplicate references")
                        .canonical_id()
                        .clone(),
                });
            }
        }
        let aliases = alias_groups
            .into_iter()
            .map(|(alias_id, mut references)| {
                (
                    alias_id,
                    references.pop().expect("validated alias reference"),
                )
            })
            .collect::<BTreeMap<_, _>>();

        for (alias_id, reference) in &aliases {
            if alias_id == reference.canonical_id() {
                return Err(RefineError::AliasSelfTarget {
                    sense_id: alias_id.clone(),
                });
            }
        }
        for alias_id in aliases.keys() {
            if canonical_senses.contains_key(alias_id) {
                return Err(RefineError::AliasSourceAlsoCanonical {
                    alias_id: alias_id.clone(),
                });
            }
        }
        for (alias_id, reference) in &aliases {
            let canonical_id = reference.canonical_id();
            if aliases.contains_key(canonical_id) {
                return Err(RefineError::AliasTargetIsAlias {
                    alias_id: alias_id.clone(),
                    target: canonical_id.clone(),
                });
            }
            if !canonical_senses.contains_key(canonical_id) {
                return Err(RefineError::AliasTargetUnknown {
                    alias_id: alias_id.clone(),
                    target: canonical_id.clone(),
                });
            }
        }

        let mut membership_counts = BTreeMap::<(NodeId, ConceptSenseId), usize>::new();
        for membership in memberships {
            *membership_counts.entry(membership).or_default() += 1;
        }
        for ((member, sense_id), count) in &membership_counts {
            if *count > 1 {
                return Err(RefineError::DuplicateMembership {
                    member: member.clone(),
                    sense_id: sense_id.clone(),
                });
            }
        }
        for (member, sense_id) in membership_counts.keys() {
            if let Some(alias) = aliases.get(sense_id) {
                return Err(RefineError::MembershipTargetsAlias {
                    member: member.clone(),
                    requested: sense_id.clone(),
                    canonical: alias.canonical_id().clone(),
                });
            }
            if !canonical_senses.contains_key(sense_id) {
                return Err(RefineError::MembershipTargetsUnknown {
                    member: member.clone(),
                    sense_id: sense_id.clone(),
                });
            }
        }

        Ok(Self {
            canonical_senses,
            memberships: membership_counts.into_keys().collect(),
            aliases,
        })
    }

    fn require_canonical(&self, requested: &ConceptSenseId) -> Result<(), RefineError> {
        if self.canonical_senses.contains_key(requested) {
            Ok(())
        } else if let Some(alias) = self.aliases.get(requested) {
            Err(RefineError::NonCanonicalAliasEndpoint {
                requested: requested.clone(),
                canonical: alias.canonical_id().clone(),
            })
        } else {
            Err(RefineError::UnknownExactSense {
                sense_id: requested.clone(),
            })
        }
    }

    fn canonical_reference(&self, sense_id: &ConceptSenseId) -> &ConceptSenseRef {
        self.canonical_senses
            .get(sense_id)
            .expect("canonical endpoint was validated")
    }

    fn is_member(&self, member: &NodeId, sense_id: &ConceptSenseId) -> bool {
        self.memberships
            .contains(&(member.clone(), sense_id.clone()))
    }

    fn members_of<'a>(
        &'a self,
        sense_id: &'a ConceptSenseId,
    ) -> impl Iterator<Item = &'a NodeId> + 'a {
        self.memberships
            .iter()
            .filter(move |(_, candidate)| candidate == sense_id)
            .map(|(member, _)| member)
    }

    fn aliases_targeting<'a>(
        &'a self,
        canonical_id: &'a ConceptSenseId,
    ) -> impl Iterator<Item = &'a ConceptAliasRef> + 'a {
        self.aliases
            .values()
            .filter(move |reference| reference.canonical_id() == canonical_id)
    }
}

/// One exact close/open step in a compiled refine plan.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefineIntent {
    /// Window-close an existing `expresses` edge.
    CloseExpresses {
        /// Member endpoint.
        member: NodeId,
        /// Exact canonical concept endpoint.
        sense_id: ConceptSenseId,
    },
    /// Open a new `expresses` edge.
    OpenExpresses {
        /// Member endpoint.
        member: NodeId,
        /// Exact canonical concept endpoint.
        sense_id: ConceptSenseId,
    },
    /// Window-close one exact canonical concept node.
    CloseConcept {
        /// Exact canonical identity.
        sense_id: ConceptSenseId,
    },
    /// Window-close a validated live alias row and its projection edge.
    CloseAlias {
        /// Exact alias source identity.
        alias_id: ConceptSenseId,
        /// Exact old canonical target.
        canonical_id: ConceptSenseId,
    },
    /// Open an exact alias node using label material retained from its
    /// validated live source row.
    OpenAlias {
        /// Exact source identity and immutable persisted label.
        label: ConceptLabelRef,
        /// Exact canonical target identity.
        canonical_id: ConceptSenseId,
    },
    /// Open the exact `alias-of` edge paired with [`Self::OpenAlias`].
    OpenAliasEdge {
        /// Exact alias source identity.
        alias_id: ConceptSenseId,
        /// Exact canonical target identity.
        canonical_id: ConceptSenseId,
    },
}

/// Deterministic validation or compilation failures.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RefineError {
    /// One exact canonical row was supplied more than once.
    #[error("duplicate live canonical sense {sense_id}")]
    DuplicateCanonicalId {
        /// Duplicated identity.
        sense_id: ConceptSenseId,
    },
    /// One exact canonical id appeared with different immutable names.
    #[error("canonical sense {sense_id} appeared with divergent immutable names")]
    DivergentCanonicalId {
        /// Conflicting identity.
        sense_id: ConceptSenseId,
    },
    /// One exact membership fact was supplied more than once.
    #[error("duplicate membership {member} -> {sense_id}")]
    DuplicateMembership {
        /// Member node.
        member: NodeId,
        /// Exact target.
        sense_id: ConceptSenseId,
    },
    /// A membership targeted an unknown exact identity.
    #[error("membership {member} targets unknown exact sense {sense_id}")]
    MembershipTargetsUnknown {
        /// Member node.
        member: NodeId,
        /// Unknown target.
        sense_id: ConceptSenseId,
    },
    /// Membership may target only canonical senses, never aliases.
    #[error("membership {member} targets alias {requested}; canonical target is {canonical}")]
    MembershipTargetsAlias {
        /// Member node.
        member: NodeId,
        /// Alias endpoint.
        requested: ConceptSenseId,
        /// Alias's canonical target.
        canonical: ConceptSenseId,
    },
    /// One alias fact was supplied more than once.
    #[error("duplicate alias source {alias_id} -> {canonical_id}")]
    DuplicateAliasSource {
        /// Duplicate source.
        alias_id: ConceptSenseId,
        /// Repeated target.
        canonical_id: ConceptSenseId,
    },
    /// One alias source appeared with divergent immutable labels or targets.
    #[error("alias source {alias_id} has divergent validated rows")]
    DivergentAliasSource {
        /// Conflicting source.
        alias_id: ConceptSenseId,
    },
    /// Alias sources may not target themselves.
    #[error("alias sense {sense_id} cannot target itself")]
    AliasSelfTarget {
        /// Self-targeting identity.
        sense_id: ConceptSenseId,
    },
    /// One live id cannot simultaneously be canonical and an alias source.
    #[error("alias source {alias_id} is also a live canonical sense")]
    AliasSourceAlsoCanonical {
        /// Conflicting identity.
        alias_id: ConceptSenseId,
    },
    /// Aliases remain single-hop and may not target another alias.
    #[error("alias {alias_id} targets alias {target}")]
    AliasTargetIsAlias {
        /// Alias source.
        alias_id: ConceptSenseId,
        /// Alias target.
        target: ConceptSenseId,
    },
    /// An alias target must be a known live canonical sense.
    #[error("alias {alias_id} targets unknown exact sense {target}")]
    AliasTargetUnknown {
        /// Alias source.
        alias_id: ConceptSenseId,
        /// Unknown target.
        target: ConceptSenseId,
    },
    /// The requested exact identity is unknown.
    #[error("refine references unknown exact sense {sense_id}")]
    UnknownExactSense {
        /// Unknown endpoint.
        sense_id: ConceptSenseId,
    },
    /// A known alias was requested where a canonical endpoint is required.
    #[error("refine endpoint {requested} is an alias; use canonical exact sense {canonical}")]
    NonCanonicalAliasEndpoint {
        /// Requested alias id.
        requested: ConceptSenseId,
        /// Required canonical id.
        canonical: ConceptSenseId,
    },
    /// A member does not express the exact source sense.
    #[error("member {member} does not express exact source sense {sense_id}")]
    MemberNotInSource {
        /// Missing member.
        member: NodeId,
        /// Required exact source.
        sense_id: ConceptSenseId,
    },
    /// A populated exact concept cannot be pruned.
    #[error("cannot prune exact sense {sense_id}: still has {count} member(s)")]
    ConceptHasMembers {
        /// Populated exact sense.
        sense_id: ConceptSenseId,
        /// Live member count.
        count: usize,
    },
    /// A source and target are the same exact identity.
    #[error("refine source and target are the same exact sense {sense_id}")]
    SelfReference {
        /// Duplicated endpoint.
        sense_id: ConceptSenseId,
    },
    /// Pruning would strand live exact aliases.
    #[error("cannot prune exact sense {sense_id}: live aliases still target it: {aliases:?}")]
    ConceptHasAliases {
        /// Targeted canonical identity.
        sense_id: ConceptSenseId,
        /// Ordered alias identities.
        aliases: Vec<ConceptSenseId>,
    },
    /// A split assigned one member more than once.
    #[error("split assigns member {member} more than once")]
    DuplicateMember {
        /// Duplicated member.
        member: NodeId,
    },
}

impl RefineOp {
    /// Compiles an exact, deterministic close/open plan without storage IO.
    pub fn compile(&self, ctx: &RefineContext) -> Result<Vec<RefineIntent>, RefineError> {
        match self {
            Self::Merge { from, to } => {
                reject_self_reference(from, to)?;
                ctx.require_canonical(from)?;
                ctx.require_canonical(to)?;
                let mut plan = Vec::new();
                for member in ctx.members_of(from) {
                    plan.push(RefineIntent::CloseExpresses {
                        member: member.clone(),
                        sense_id: from.clone(),
                    });
                    if !ctx.is_member(member, to) {
                        plan.push(RefineIntent::OpenExpresses {
                            member: member.clone(),
                            sense_id: to.clone(),
                        });
                    }
                }
                for alias in ctx.aliases_targeting(from) {
                    plan.push(RefineIntent::CloseAlias {
                        alias_id: alias.sense_id().clone(),
                        canonical_id: from.clone(),
                    });
                    plan.push(RefineIntent::OpenAlias {
                        label: ConceptLabelRef::from(alias),
                        canonical_id: to.clone(),
                    });
                    plan.push(RefineIntent::OpenAliasEdge {
                        alias_id: alias.sense_id().clone(),
                        canonical_id: to.clone(),
                    });
                }
                plan.push(RefineIntent::CloseConcept {
                    sense_id: from.clone(),
                });
                plan.push(RefineIntent::OpenAlias {
                    label: ConceptLabelRef::from(ctx.canonical_reference(from)),
                    canonical_id: to.clone(),
                });
                plan.push(RefineIntent::OpenAliasEdge {
                    alias_id: from.clone(),
                    canonical_id: to.clone(),
                });
                Ok(plan)
            }
            Self::Split { source, targets } => {
                if targets.iter().any(|(_, target)| target == source) {
                    return Err(RefineError::SelfReference {
                        sense_id: source.clone(),
                    });
                }
                ctx.require_canonical(source)?;

                let exact_targets = targets
                    .iter()
                    .map(|(_, target)| target)
                    .collect::<BTreeSet<_>>();
                for target in exact_targets {
                    ctx.require_canonical(target)?;
                }
                let mut grouped = BTreeMap::<NodeId, BTreeSet<ConceptSenseId>>::new();
                let mut counts = BTreeMap::<NodeId, usize>::new();
                for (member, target) in targets {
                    grouped
                        .entry(member.clone())
                        .or_default()
                        .insert(target.clone());
                    *counts.entry(member.clone()).or_default() += 1;
                }
                if let Some(member) = counts
                    .iter()
                    .find_map(|(member, count)| (*count > 1).then(|| member.clone()))
                {
                    return Err(RefineError::DuplicateMember { member });
                }
                let assignments = grouped
                    .into_iter()
                    .map(|(member, targets)| {
                        (
                            member,
                            targets.into_iter().next().expect("one split target"),
                        )
                    })
                    .collect::<Vec<_>>();
                for (member, _) in &assignments {
                    if !ctx.is_member(member, source) {
                        return Err(RefineError::MemberNotInSource {
                            member: member.clone(),
                            sense_id: source.clone(),
                        });
                    }
                }

                let mut plan = Vec::new();
                for (member, target) in assignments {
                    plan.push(RefineIntent::CloseExpresses {
                        member: member.clone(),
                        sense_id: source.clone(),
                    });
                    if !ctx.is_member(&member, &target) {
                        plan.push(RefineIntent::OpenExpresses {
                            member,
                            sense_id: target,
                        });
                    }
                }
                Ok(plan)
            }
            Self::Repoint {
                member_id,
                from,
                to,
            } => {
                reject_self_reference(from, to)?;
                ctx.require_canonical(from)?;
                ctx.require_canonical(to)?;
                if !ctx.is_member(member_id, from) {
                    return Err(RefineError::MemberNotInSource {
                        member: member_id.clone(),
                        sense_id: from.clone(),
                    });
                }
                let mut plan = vec![RefineIntent::CloseExpresses {
                    member: member_id.clone(),
                    sense_id: from.clone(),
                }];
                if !ctx.is_member(member_id, to) {
                    plan.push(RefineIntent::OpenExpresses {
                        member: member_id.clone(),
                        sense_id: to.clone(),
                    });
                }
                Ok(plan)
            }
            Self::Prune { sense_id } => {
                ctx.require_canonical(sense_id)?;
                let count = ctx.members_of(sense_id).count();
                if count > 0 {
                    return Err(RefineError::ConceptHasMembers {
                        sense_id: sense_id.clone(),
                        count,
                    });
                }
                let aliases = ctx
                    .aliases_targeting(sense_id)
                    .map(|alias| alias.sense_id().clone())
                    .collect::<Vec<_>>();
                if !aliases.is_empty() {
                    return Err(RefineError::ConceptHasAliases {
                        sense_id: sense_id.clone(),
                        aliases,
                    });
                }
                Ok(vec![RefineIntent::CloseConcept {
                    sense_id: sense_id.clone(),
                }])
            }
        }
    }
}

fn reject_self_reference(from: &ConceptSenseId, to: &ConceptSenseId) -> Result<(), RefineError> {
    if from == to {
        Err(RefineError::SelfReference {
            sense_id: from.clone(),
        })
    } else {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ConfidenceTier, Edge, EdgeFamily, Node, NodeCore, NodeIdBuilder, Scope,
        Snapshot, SnapshotWindow,
    };
    use pretty_assertions::assert_eq;
    use smol_str::SmolStr;

    use super::*;

    mod positions {
        include!(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/positions/mod.rs"
        ));
    }

    fn id(n: u64) -> ConceptSenseId {
        ConceptSenseId::from_mint_key(
            uuid::Uuid::parse_str(&format!("00000000-0000-4000-8000-{n:012x}")).unwrap(),
        )
        .unwrap()
    }

    fn reference(sense_id: &ConceptSenseId, name: &str) -> ConceptSenseRef {
        ConceptSenseRef::from_node(&Node {
            core: NodeCore {
                id: sense_id.as_node_id().clone(),
                scope: Scope::Corpus,
                kind: SmolStr::from("concept.Concept"),
                name: SmolStr::from(name),
                locator: None,
                content: Some("grounded".to_owned()),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            axes: hylla_model::AxisWindows::open(positions::initial()).unwrap(),
            version: SnapshotWindow::open(Snapshot::new(Snapshot::SCALE)),
            enrichment: None,
        })
        .unwrap()
    }

    fn alias_reference(
        sense_id: &ConceptSenseId,
        name: &str,
        canonical: &ConceptSenseRef,
    ) -> ConceptAliasRef {
        let node = Node {
            core: NodeCore {
                id: sense_id.as_node_id().clone(),
                scope: Scope::Corpus,
                kind: SmolStr::from("concept.ConceptAlias"),
                name: SmolStr::from(name),
                locator: None,
                content: Some(canonical.sense_id().as_str().to_owned()),
                veracity: None,
                embedding_rejected: false,
                external_calls: Vec::new(),
                split_label: None,
                structural_only: false,
            },
            axes: hylla_model::AxisWindows::open(positions::initial()).unwrap(),
            version: SnapshotWindow::open(Snapshot::new(Snapshot::SCALE)),
            enrichment: None,
        };
        let edge = Edge {
            from: sense_id.as_node_id().clone(),
            to: canonical.sense_id().as_node_id().clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some(SmolStr::from("alias-of")),
            scope: Scope::Corpus,
            algo_provenance: SmolStr::from("concept-refine@v1"),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            axes: hylla_model::AxisWindows::open(positions::initial()).unwrap(),
            version: SnapshotWindow::open(Snapshot::new(Snapshot::SCALE)),
        };
        ConceptAliasRef::from_live_parts(&node, &edge, canonical).unwrap()
    }

    fn member(segment: &str) -> NodeId {
        NodeIdBuilder::new(&ArtifactRef::new("github.com/me/foo", "main").unwrap())
            .segment(segment)
            .build()
    }

    fn context(
        canonicals: &[(ConceptSenseId, &str)],
        memberships: Vec<(NodeId, ConceptSenseId)>,
        aliases: Vec<(ConceptSenseId, ConceptSenseId)>,
    ) -> RefineContext {
        let canonical_refs = canonicals
            .iter()
            .map(|(sense_id, slug)| reference(sense_id, slug))
            .collect::<Vec<_>>();
        let alias_refs = aliases
            .into_iter()
            .map(|(alias_id, canonical_id)| {
                let canonical = canonical_refs
                    .iter()
                    .find(|reference| reference.sense_id() == &canonical_id)
                    .cloned()
                    .unwrap_or_else(|| reference(&canonical_id, "external-target"));
                alias_reference(&alias_id, "persisted-alias", &canonical)
            })
            .collect();
        RefineContext::new(canonical_refs, memberships, alias_refs).unwrap()
    }

    #[test]
    fn merge_repoints_members_aliases_and_closes_exact_source() {
        let from = id(1);
        let to = id(2);
        let old_alias = id(3);
        let m = member("m");
        let old_alias_label = ConceptLabelRef::from(&alias_reference(
            &old_alias,
            "persisted-alias",
            &reference(&from, "shared"),
        ));
        let from_label = ConceptLabelRef::from(&reference(&from, "shared"));
        let ctx = context(
            &[(from.clone(), "shared"), (to.clone(), "shared")],
            vec![(m.clone(), from.clone())],
            vec![(old_alias.clone(), from.clone())],
        );
        assert_eq!(
            RefineOp::Merge {
                from: from.clone(),
                to: to.clone(),
            }
            .compile(&ctx)
            .unwrap(),
            vec![
                RefineIntent::CloseExpresses {
                    member: m.clone(),
                    sense_id: from.clone(),
                },
                RefineIntent::OpenExpresses {
                    member: m,
                    sense_id: to.clone(),
                },
                RefineIntent::CloseAlias {
                    alias_id: old_alias.clone(),
                    canonical_id: from.clone(),
                },
                RefineIntent::OpenAlias {
                    label: old_alias_label,
                    canonical_id: to.clone(),
                },
                RefineIntent::OpenAliasEdge {
                    alias_id: old_alias,
                    canonical_id: to.clone(),
                },
                RefineIntent::CloseConcept {
                    sense_id: from.clone(),
                },
                RefineIntent::OpenAlias {
                    label: from_label,
                    canonical_id: to.clone(),
                },
                RefineIntent::OpenAliasEdge {
                    alias_id: from,
                    canonical_id: to,
                },
            ]
        );
    }

    #[test]
    fn shuffled_valid_context_and_split_targets_produce_identical_plans() {
        let source = id(10);
        let first = id(11);
        let second = id(12);
        let first_alias = id(13);
        let second_alias = id(14);
        let m1 = member("a");
        let m2 = member("b");
        let left = context(
            &[
                (source.clone(), "source"),
                (first.clone(), "target"),
                (second.clone(), "target"),
            ],
            vec![(m1.clone(), source.clone()), (m2.clone(), source.clone())],
            vec![
                (second_alias.clone(), source.clone()),
                (first_alias.clone(), source.clone()),
            ],
        );
        let right = context(
            &[
                (second.clone(), "target"),
                (first.clone(), "target"),
                (source.clone(), "source"),
            ],
            vec![(m2.clone(), source.clone()), (m1.clone(), source.clone())],
            vec![
                (first_alias, source.clone()),
                (second_alias, source.clone()),
            ],
        );
        let a = RefineOp::Split {
            source: source.clone(),
            targets: vec![(m2.clone(), second.clone()), (m1.clone(), first.clone())],
        }
        .compile(&left)
        .unwrap();
        let b = RefineOp::Split {
            source: source.clone(),
            targets: vec![(m1, first.clone()), (m2, second)],
        }
        .compile(&right)
        .unwrap();
        assert_eq!(a, b);
        assert_eq!(
            RefineOp::Merge {
                from: source.clone(),
                to: first.clone(),
            }
            .compile(&left)
            .unwrap(),
            RefineOp::Merge {
                from: source,
                to: first,
            }
            .compile(&right)
            .unwrap()
        );
    }

    #[test]
    fn equal_slug_distinct_ids_are_accepted_and_isolated() {
        let first = id(20);
        let second = id(21);
        let m = member("only-first");
        let ctx = context(
            &[(first.clone(), "homonym"), (second.clone(), "homonym")],
            vec![(m.clone(), first.clone())],
            Vec::new(),
        );
        assert_eq!(
            RefineOp::Split {
                source: first.clone(),
                targets: vec![(m.clone(), second.clone())],
            }
            .compile(&ctx)
            .unwrap(),
            vec![
                RefineIntent::CloseExpresses {
                    member: m.clone(),
                    sense_id: first.clone(),
                },
                RefineIntent::OpenExpresses {
                    member: m.clone(),
                    sense_id: second.clone(),
                },
            ]
        );
        assert_eq!(
            RefineOp::Prune {
                sense_id: second.clone(),
            }
            .compile(&ctx)
            .unwrap(),
            vec![RefineIntent::CloseConcept {
                sense_id: second.clone(),
            }]
        );
        assert_eq!(
            RefineOp::Repoint {
                member_id: m.clone(),
                from: first.clone(),
                to: second.clone(),
            }
            .compile(&ctx)
            .unwrap(),
            vec![
                RefineIntent::CloseExpresses {
                    member: m.clone(),
                    sense_id: first,
                },
                RefineIntent::OpenExpresses {
                    member: m,
                    sense_id: second,
                },
            ]
        );
    }

    #[test]
    fn preexisting_opaque_alias_merge_compiles_and_mints_without_label_reconstruction() {
        let from = id(22);
        let to = id(23);
        let alias_id = id(24);
        let from_ref = reference(&from, "canonical-from");
        let to_ref = reference(&to, "canonical-to");
        let alias_ref = alias_reference(&alias_id, "persisted-old", &from_ref);
        let ctx = RefineContext::new(vec![from_ref, to_ref], Vec::new(), vec![alias_ref]).unwrap();
        let plan = RefineOp::Merge {
            from: from.clone(),
            to: to.clone(),
        }
        .compile(&ctx)
        .unwrap();
        let (label, canonical_id) = plan
            .iter()
            .find_map(|intent| match intent {
                RefineIntent::OpenAlias {
                    label,
                    canonical_id,
                } if label.sense_id() == &alias_id => Some((label, canonical_id)),
                _ => None,
            })
            .expect("repointed existing alias intent");

        let node = crate::concept_sense_alias_node(
            label,
            canonical_id,
            hylla_model::AxisWindows::open(positions::initial()).unwrap(),
        )
        .unwrap();
        let edge = crate::sense_alias_of_edge(
            label.sense_id(),
            canonical_id,
            hylla_model::AxisWindows::open(positions::initial()).unwrap(),
        )
        .unwrap();
        assert_eq!(node.core.id, alias_id.clone().into_node_id());
        assert_eq!(node.core.name.as_str(), "persisted-old");
        assert_eq!(node.core.content.as_deref(), Some(to.as_str()));
        assert_eq!(edge.from, alias_id.into_node_id());
        assert_eq!(edge.to, to.into_node_id());
    }

    #[test]
    fn demoted_opaque_canonical_merge_compiles_and_mints_with_its_persisted_label() {
        let from = id(25);
        let to = id(26);
        let ctx = RefineContext::new(
            vec![
                reference(&from, "demoted-name"),
                reference(&to, "survivor-name"),
            ],
            Vec::new(),
            Vec::new(),
        )
        .unwrap();
        let plan = RefineOp::Merge {
            from: from.clone(),
            to: to.clone(),
        }
        .compile(&ctx)
        .unwrap();
        let (label, canonical_id) = plan
            .iter()
            .find_map(|intent| match intent {
                RefineIntent::OpenAlias {
                    label,
                    canonical_id,
                } if label.sense_id() == &from => Some((label, canonical_id)),
                _ => None,
            })
            .expect("demoted canonical alias intent");

        let node = crate::concept_sense_alias_node(
            label,
            canonical_id,
            hylla_model::AxisWindows::open(positions::initial()).unwrap(),
        )
        .unwrap();
        let edge = crate::sense_alias_of_edge(
            label.sense_id(),
            canonical_id,
            hylla_model::AxisWindows::open(positions::initial()).unwrap(),
        )
        .unwrap();
        assert_eq!(node.core.id, from.clone().into_node_id());
        assert_eq!(node.core.name.as_str(), "demoted-name");
        assert_eq!(node.core.content.as_deref(), Some(to.as_str()));
        assert_eq!(edge.from, from.into_node_id());
        assert_eq!(edge.to, to.into_node_id());
    }

    #[test]
    fn split_preserves_no_extraction_duplicate_and_self_guards() {
        let source = id(30);
        let target = id(31);
        let stranger = member("stranger");
        let ctx = context(
            &[(source.clone(), "source"), (target.clone(), "target")],
            Vec::new(),
            Vec::new(),
        );
        assert_eq!(
            RefineOp::Split {
                source: source.clone(),
                targets: vec![(stranger.clone(), target.clone())],
            }
            .compile(&ctx),
            Err(RefineError::MemberNotInSource {
                member: stranger.clone(),
                sense_id: source.clone(),
            })
        );
        assert_eq!(
            RefineOp::Split {
                source: source.clone(),
                targets: vec![
                    (stranger.clone(), target.clone()),
                    (stranger.clone(), target),
                ],
            }
            .compile(&ctx),
            Err(RefineError::DuplicateMember {
                member: stranger.clone(),
            })
        );
        assert_eq!(
            RefineOp::Split {
                source: source.clone(),
                targets: vec![(stranger, source.clone())],
            }
            .compile(&ctx),
            Err(RefineError::SelfReference { sense_id: source })
        );
    }

    #[test]
    fn duplicate_target_open_is_suppressed_for_merge_and_repoint() {
        let from = id(40);
        let to = id(41);
        let m = member("dual");
        let ctx = context(
            &[(from.clone(), "from"), (to.clone(), "to")],
            vec![(m.clone(), from.clone()), (m.clone(), to.clone())],
            Vec::new(),
        );
        let merge = RefineOp::Merge {
            from: from.clone(),
            to: to.clone(),
        }
        .compile(&ctx)
        .unwrap();
        assert!(!merge.iter().any(|intent| matches!(
            intent,
            RefineIntent::OpenExpresses { member, sense_id }
                if member == &m && sense_id == &to
        )));
        assert_eq!(
            RefineOp::Repoint {
                member_id: m.clone(),
                from: from.clone(),
                to,
            }
            .compile(&ctx)
            .unwrap(),
            vec![RefineIntent::CloseExpresses {
                member: m,
                sense_id: from,
            }]
        );
    }

    #[test]
    fn prune_preserves_member_and_alias_guards() {
        let canonical = id(50);
        let alias = id(51);
        let m = member("m");
        let populated = context(
            &[(canonical.clone(), "canonical")],
            vec![(m, canonical.clone())],
            Vec::new(),
        );
        assert_eq!(
            RefineOp::Prune {
                sense_id: canonical.clone(),
            }
            .compile(&populated),
            Err(RefineError::ConceptHasMembers {
                sense_id: canonical.clone(),
                count: 1,
            })
        );
        let targeted = context(
            &[(canonical.clone(), "canonical")],
            Vec::new(),
            vec![(alias.clone(), canonical.clone())],
        );
        assert_eq!(
            RefineOp::Prune {
                sense_id: canonical.clone(),
            }
            .compile(&targeted),
            Err(RefineError::ConceptHasAliases {
                sense_id: canonical,
                aliases: vec![alias],
            })
        );
    }

    #[test]
    fn endpoint_classification_checks_self_then_alias_then_unknown() {
        let canonical = id(60);
        let alias = id(61);
        let unknown = id(62);
        let ctx = context(
            &[(canonical.clone(), "canonical")],
            Vec::new(),
            vec![(alias.clone(), canonical.clone())],
        );
        assert_eq!(
            RefineOp::Merge {
                from: alias.clone(),
                to: alias.clone(),
            }
            .compile(&ctx),
            Err(RefineError::SelfReference {
                sense_id: alias.clone(),
            })
        );
        assert_eq!(
            RefineOp::Merge {
                from: alias.clone(),
                to: canonical.clone(),
            }
            .compile(&ctx),
            Err(RefineError::NonCanonicalAliasEndpoint {
                requested: alias,
                canonical: canonical.clone(),
            })
        );
        assert_eq!(
            RefineOp::Prune {
                sense_id: unknown.clone(),
            }
            .compile(&ctx),
            Err(RefineError::UnknownExactSense { sense_id: unknown })
        );
    }

    #[test]
    fn split_error_order_is_self_source_target_duplicate_then_membership() {
        let source = id(63);
        let target = id(64);
        let alias = id(65);
        let m = member("m");
        let ctx = context(
            &[(source.clone(), "source"), (target.clone(), "target")],
            Vec::new(),
            vec![(alias.clone(), target.clone())],
        );
        assert_eq!(
            RefineOp::Split {
                source: alias.clone(),
                targets: vec![(m.clone(), alias.clone())],
            }
            .compile(&ctx),
            Err(RefineError::SelfReference {
                sense_id: alias.clone(),
            })
        );
        assert_eq!(
            RefineOp::Split {
                source: alias.clone(),
                targets: vec![(m.clone(), target.clone())],
            }
            .compile(&ctx),
            Err(RefineError::NonCanonicalAliasEndpoint {
                requested: alias.clone(),
                canonical: target.clone(),
            })
        );
        assert_eq!(
            RefineOp::Split {
                source: source.clone(),
                targets: vec![(m.clone(), alias.clone()), (m.clone(), alias.clone()),],
            }
            .compile(&ctx),
            Err(RefineError::NonCanonicalAliasEndpoint {
                requested: alias,
                canonical: target.clone(),
            })
        );
        assert_eq!(
            RefineOp::Split {
                source: source.clone(),
                targets: vec![(m.clone(), target.clone()), (m.clone(), target.clone()),],
            }
            .compile(&ctx),
            Err(RefineError::DuplicateMember { member: m.clone() })
        );
        assert_eq!(
            RefineOp::Split {
                source: source.clone(),
                targets: vec![(m.clone(), target)],
            }
            .compile(&ctx),
            Err(RefineError::MemberNotInSource {
                member: m,
                sense_id: source,
            })
        );
    }

    #[test]
    fn constructor_rejects_canonical_and_membership_corruption() {
        let canonical = id(70);
        let other = id(71);
        let m = member("m");
        assert_eq!(
            RefineContext::new(
                vec![reference(&canonical, "same"), reference(&canonical, "same"),],
                Vec::new(),
                Vec::new(),
            ),
            Err(RefineError::DuplicateCanonicalId {
                sense_id: canonical.clone(),
            })
        );
        assert!(matches!(
            RefineContext::new(
                vec![
                    reference(&canonical, "alpha"),
                    reference(&canonical, "beta"),
                ],
                Vec::new(),
                Vec::new(),
            ),
            Err(RefineError::DivergentCanonicalId { sense_id, .. })
                if sense_id == canonical
        ));
        assert_eq!(
            RefineContext::new(
                vec![reference(&canonical, "canonical")],
                vec![
                    (m.clone(), canonical.clone()),
                    (m.clone(), canonical.clone()),
                ],
                Vec::new(),
            ),
            Err(RefineError::DuplicateMembership {
                member: m.clone(),
                sense_id: canonical.clone(),
            })
        );
        assert_eq!(
            RefineContext::new(
                vec![reference(&canonical, "canonical")],
                vec![(m.clone(), other.clone())],
                Vec::new(),
            ),
            Err(RefineError::MembershipTargetsUnknown {
                member: m,
                sense_id: other,
            })
        );
    }

    #[test]
    fn constructor_rejects_every_alias_corruption_class() {
        let canonical = id(80);
        let alias = id(81);
        let second_alias = id(82);
        let other = id(83);
        let refs = || vec![reference(&canonical, "canonical")];
        let canonical_ref = reference(&canonical, "canonical");
        let other_ref = reference(&other, "other");
        let alias_ref = alias_reference(&alias, "alias", &canonical_ref);
        assert_eq!(
            RefineContext::new(refs(), Vec::new(), vec![alias_ref.clone(), alias_ref],),
            Err(RefineError::DuplicateAliasSource {
                alias_id: alias.clone(),
                canonical_id: canonical.clone(),
            })
        );
        assert!(matches!(
            RefineContext::new(
                refs(),
                Vec::new(),
                vec![
                    alias_reference(&alias, "first-label", &canonical_ref),
                    alias_reference(&alias, "second-label", &canonical_ref),
                ],
            ),
            Err(RefineError::DivergentAliasSource { alias_id, .. })
                if alias_id == alias
        ));
        assert!(matches!(
            RefineContext::new(
                vec![
                    reference(&canonical, "canonical"),
                    reference(&other, "other"),
                ],
                Vec::new(),
                vec![
                    alias_reference(&alias, "same-label", &canonical_ref),
                    alias_reference(&alias, "same-label", &other_ref),
                ],
            ),
            Err(RefineError::DivergentAliasSource { alias_id, .. })
                if alias_id == alias
        ));
        assert_eq!(
            RefineContext::new(
                refs(),
                Vec::new(),
                vec![alias_reference(&canonical, "source-overlap", &other_ref)],
            ),
            Err(RefineError::AliasSourceAlsoCanonical {
                alias_id: canonical.clone(),
            })
        );
        assert_eq!(
            RefineContext::new(
                refs(),
                Vec::new(),
                vec![
                    alias_reference(
                        &alias,
                        "first-alias",
                        &reference(&second_alias, "second-alias"),
                    ),
                    alias_reference(&second_alias, "second-alias", &canonical_ref),
                ],
            ),
            Err(RefineError::AliasTargetIsAlias {
                alias_id: alias.clone(),
                target: second_alias.clone(),
            })
        );
        assert_eq!(
            RefineContext::new(
                refs(),
                Vec::new(),
                vec![alias_reference(&alias, "alias", &other_ref)],
            ),
            Err(RefineError::AliasTargetUnknown {
                alias_id: alias,
                target: other,
            })
        );
    }

    #[test]
    fn constructor_rejects_membership_to_known_alias() {
        let canonical = id(90);
        let alias = id(91);
        let m = member("m");
        assert_eq!(
            RefineContext::new(
                vec![reference(&canonical, "canonical")],
                vec![(m.clone(), alias.clone())],
                vec![alias_reference(
                    &alias,
                    "alias",
                    &reference(&canonical, "canonical"),
                )],
            ),
            Err(RefineError::MembershipTargetsAlias {
                member: m,
                requested: alias,
                canonical,
            })
        );
    }
}
