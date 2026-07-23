//! Concept-refinement operations: the PURE planning half of the phase-2
//! per-corpus refine pass (SPEC §4.11.1(2), §4.10 ConceptAlias node form,
//! DL-89) — merge / split / repoint / prune decided over ALREADY-looked-up
//! membership, emitting a typed close+open INTENT plan, never touching storage
//! and never a `ChangeSet`.
//!
//! Split from the storage-backed leg on purpose (mirrors [`crate::mint`]'s
//! pure/handler split): [`RefineOp::compile`] decides WHAT window-closes and
//! opens; E7b compiles that plan into a scoped `ChangeSet` against the live
//! graph, and E7c funnels it through the MCP authority gate. Keeping the
//! decision pure makes every invariant here — no-member-extraction on split,
//! one-canonical on merge, close-never-delete on prune — exhaustively testable
//! without a database.
//!
//! **No new-member extraction (SPEC §4.11.1(2)).** Refine only re-points
//! membership that ALREADY exists: a split/repoint targeting a member not
//! edged through the source is a typed [`RefineError::MemberNotInSource`] fail,
//! never a silent extraction of a fresh member.

use std::collections::BTreeSet;

use hylla_model::NodeId;
use thiserror::Error;

use crate::slug::ConceptSlug;

/// A single refinement the user/agent requested over existing concept
/// membership (SPEC §4.11.1(2)). Compiled to a [`RefineIntent`] plan by
/// [`RefineOp::compile`]; NEVER extracts new members (see module doc).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefineOp {
    /// Merge concept `from_slug` INTO `to_slug`: repoint every member that
    /// expresses `from` onto `to`, supersede `from`'s canonical node, and
    /// leave a `concept.ConceptAlias` redirect (§4.10). One-canonical: only
    /// `to` remains a live `concept.Concept` afterward.
    Merge {
        /// The concept being merged away (becomes an alias of `to_slug`).
        from_slug: ConceptSlug,
        /// The surviving canonical concept.
        to_slug: ConceptSlug,
    },
    /// Split `source_slug`'s membership across `targets`: each already-present
    /// member is repointed onto its named target concept. Members not edged
    /// through `source_slug` fail loud (no extraction). `source_slug` is left
    /// canonical (it may retain un-split members).
    Split {
        /// The concept whose members are being redistributed.
        source_slug: ConceptSlug,
        /// `(member node, target concept slug)` re-point assignments; every
        /// `member` MUST already express `source_slug`.
        targets: Vec<(NodeId, ConceptSlug)>,
    },
    /// Move a single already-present member from `from_slug` to `to_slug`
    /// (the one-member special case of [`RefineOp::Split`]).
    Repoint {
        /// The member node being moved; MUST already express `from_slug`.
        member_id: NodeId,
        /// The concept the member currently expresses.
        from_slug: ConceptSlug,
        /// The concept the member should express instead.
        to_slug: ConceptSlug,
    },
    /// Retire a concept that has NO remaining members: window-close its
    /// canonical node (never a row delete — time-travel keeps the history).
    /// A concept still holding members fails loud (repoint/merge first).
    Prune {
        /// The zero-member concept to window-close.
        slug: ConceptSlug,
    },
}

/// The already-looked-up graph state [`RefineOp::compile`] decides over — the
/// pure counterpart of E7b's storage reads (like [`crate::mint::upsert`]'s
/// `existing: Option<&Concept>`). Carries only what the refine decision needs:
/// the current open `expresses` membership and the set of canonical concept
/// slugs, so compile can validate slugs/edges WITHOUT any IO.
#[derive(Debug, Clone, Default)]
pub struct RefineContext {
    /// Open `expresses` links as `(member node id, concept slug it expresses)`.
    pub expresses: Vec<(NodeId, ConceptSlug)>,
    /// Slugs with a live canonical `concept.Concept` node at HEAD. An op
    /// naming a slug absent here is [`RefineError::UnknownSlug`].
    pub known_slugs: BTreeSet<ConceptSlug>,
    /// Live `concept.ConceptAlias` redirects as `(alias slug, canonical slug
    /// it currently points at)`. Load-bearing for the stale-alias-chain
    /// invariant: merging away a slug that PRE-EXISTING aliases point at must
    /// re-point those aliases onto the survivor in the SAME plan, else
    /// [`crate::mint::resolve_through_alias`]'s single-hop contract breaks
    /// (`a→b`, then `b→c` merged, would strand `a` on the now-aliased `b`).
    pub aliases: Vec<(ConceptSlug, ConceptSlug)>,
}

impl RefineContext {
    /// Fail-loud presence check: an op naming an absent slug is a caller bug
    /// (stale/typo'd slug), never a silent no-op (§1.1.22, fail-loud always).
    fn require_known(&self, slug: &ConceptSlug) -> Result<(), RefineError> {
        if self.known_slugs.contains(slug) {
            Ok(())
        } else {
            Err(RefineError::UnknownSlug { slug: slug.clone() })
        }
    }

    /// Whether `member` currently expresses `slug` — the `expresses`-edge
    /// existence probe split/repoint gate on (no extraction of a missing one).
    fn is_member(&self, member: &NodeId, slug: &ConceptSlug) -> bool {
        self.expresses.iter().any(|(m, s)| m == member && s == slug)
    }

    /// Iterates the member nodes currently expressing `slug`.
    fn members_of<'a>(&'a self, slug: &'a ConceptSlug) -> impl Iterator<Item = &'a NodeId> + 'a {
        self.expresses
            .iter()
            .filter(move |(_, s)| s == slug)
            .map(|(m, _)| m)
    }

    /// Iterates the alias slugs whose `concept.ConceptAlias` redirect currently
    /// points at `canonical` — the pre-existing aliases a merge AWAY-from
    /// `canonical` must re-point onto the survivor (stale-alias-chain fix).
    fn aliases_targeting<'a>(
        &'a self,
        canonical: &'a ConceptSlug,
    ) -> impl Iterator<Item = &'a ConceptSlug> + 'a {
        self.aliases
            .iter()
            .filter(move |(_, c)| c == canonical)
            .map(|(a, _)| a)
    }
}

/// One typed close/open step of a compiled refine plan. All refine rows
/// window-close and open at [`crate::mint::REFINE_VERSION`] (band 2, strictly
/// forward of `CONCEPT_VERSION`) — E7b stamps that band when it lowers these
/// intents to `Node`/`Edge` values, so the intent itself stays band-agnostic.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum RefineIntent {
    /// Window-close the existing `expresses` edge `member → concept`.
    CloseExpresses {
        /// The member end of the edge.
        member: NodeId,
        /// The concept the edge currently points at.
        concept: ConceptSlug,
    },
    /// Open a fresh `expresses` edge `member → concept`.
    OpenExpresses {
        /// The member end of the new edge.
        member: NodeId,
        /// The concept the member now expresses.
        concept: ConceptSlug,
    },
    /// Window-close a `concept.Concept` node (merged-away or pruned) — the
    /// one-canonical / retire step, never a delete.
    CloseConcept {
        /// The concept whose canonical node is superseded.
        slug: ConceptSlug,
    },
    /// Window-close a PRE-EXISTING `concept.ConceptAlias` node + its `alias-of`
    /// edge because its `canonical` is being merged away — paired with a fresh
    /// [`RefineIntent::OpenAlias`]/[`RefineIntent::OpenAliasEdge`] re-pointing
    /// the same `alias` onto the survivor. Keeps aliases single-hop so
    /// [`crate::mint::resolve_through_alias`] never needs a transitive walk.
    CloseAlias {
        /// The alias slug whose stale redirect is superseded.
        alias: ConceptSlug,
        /// The now-merged-away canonical the stale redirect pointed at.
        canonical: ConceptSlug,
    },
    /// Open the `concept.ConceptAlias` node redirecting `alias → canonical`
    /// (§4.10 node form). Built by [`crate::mint::concept_alias_node`].
    OpenAlias {
        /// The merged-away slug.
        alias: ConceptSlug,
        /// The surviving canonical slug it redirects to.
        canonical: ConceptSlug,
    },
    /// Open the `alias-of` edge projecting the alias node onto its canonical
    /// concept. Built by [`crate::mint::alias_of_edge`].
    OpenAliasEdge {
        /// The alias slug.
        alias: ConceptSlug,
        /// The canonical slug.
        canonical: ConceptSlug,
    },
}

/// Fail-loud reasons a [`RefineOp`] cannot compile — every one a caller bug
/// caught BEFORE any write (typed, never string-matched, never silent).
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum RefineError {
    /// An op named a slug with no live canonical concept node.
    #[error("refine references unknown concept slug: {slug}")]
    UnknownSlug {
        /// The absent slug.
        slug: ConceptSlug,
    },
    /// A split/repoint named a member that does NOT already express the source
    /// concept — refine never extracts a fresh member (SPEC §4.11.1(2)).
    #[error("member {member} is not a member of concept {slug} — refine does not extract members")]
    MemberNotInSource {
        /// The member node that is not edged through `slug`.
        member: NodeId,
        /// The source concept the member was expected to express.
        slug: ConceptSlug,
    },
    /// A prune targeted a concept that still holds members — it must be
    /// repointed/merged empty first (window-close-never-delete keeps history).
    #[error("cannot prune concept {slug}: still has {count} member(s)")]
    ConceptHasMembers {
        /// The still-populated concept.
        slug: ConceptSlug,
        /// How many members remain.
        count: usize,
    },
    /// A merge/repoint/split named the same slug on both ends — a no-op that
    /// is a caller bug, not a silently-dropped request. On split it is
    /// especially dangerous: a `(member, source)` target compiles to a lone
    /// `CloseExpresses` (the re-open is skipped because the member already
    /// expresses the source) = SILENT membership DELETION. Rejected here.
    #[error("refine source and target are the same concept: {slug}")]
    SelfReference {
        /// The duplicated slug.
        slug: ConceptSlug,
    },
    /// A prune targeted a concept that live `concept.ConceptAlias` redirects
    /// still point at — window-closing it would strand those aliases on a
    /// closed canonical, breaking [`crate::mint::resolve_through_alias`]'s
    /// resolve-onto-canonical contract. Same fail-loud class as
    /// [`RefineError::ConceptHasMembers`]: repoint/merge the aliases first.
    #[error(
        "cannot prune concept {slug}: live aliases still target it — merge/repoint them first: {aliases:?}"
    )]
    ConceptHasAliases {
        /// The concept still targeted by aliases.
        slug: ConceptSlug,
        /// The alias slugs that would be stranded.
        aliases: Vec<ConceptSlug>,
    },
    /// A split assigned the same member more than once — an internally
    /// inconsistent plan (the same `expresses` edge would close twice /
    /// contradictory targets). Rejected here so the compiled plan can never
    /// double-close one edge; fail-loud, never a silent last-wins dedup.
    #[error("split assigns member {member} more than once")]
    DuplicateMember {
        /// The member named in multiple `targets` entries.
        member: NodeId,
    },
}

impl RefineOp {
    /// Compiles this op into a typed close+open [`RefineIntent`] plan over the
    /// already-looked-up `ctx` — PURE, no storage (see module doc). E7b lowers
    /// the plan to a scoped `ChangeSet` at [`crate::mint::REFINE_VERSION`].
    ///
    /// # Errors
    /// - [`RefineError::UnknownSlug`] — an op end names no live concept.
    /// - [`RefineError::MemberNotInSource`] — split/repoint member not already
    ///   edged through the source (no extraction).
    /// - [`RefineError::ConceptHasMembers`] — prune of a non-empty concept.
    /// - [`RefineError::ConceptHasAliases`] — prune of a concept live aliases
    ///   still target (would strand them).
    /// - [`RefineError::SelfReference`] — merge/repoint/split onto the same slug.
    /// - [`RefineError::DuplicateMember`] — a split assigns one member twice.
    pub fn compile(&self, ctx: &RefineContext) -> Result<Vec<RefineIntent>, RefineError> {
        match self {
            RefineOp::Merge { from_slug, to_slug } => {
                if from_slug == to_slug {
                    return Err(RefineError::SelfReference {
                        slug: from_slug.clone(),
                    });
                }
                ctx.require_known(from_slug)?;
                ctx.require_known(to_slug)?;
                let mut plan = Vec::new();
                // Repoint every member off the merged-away concept onto the
                // survivor. Skip re-opening when the member ALREADY expresses
                // `to` — else the plan would open a duplicate of a live edge.
                for member in ctx.members_of(from_slug) {
                    plan.push(RefineIntent::CloseExpresses {
                        member: member.clone(),
                        concept: from_slug.clone(),
                    });
                    if !ctx.is_member(member, to_slug) {
                        plan.push(RefineIntent::OpenExpresses {
                            member: member.clone(),
                            concept: to_slug.clone(),
                        });
                    }
                }
                // Stale-alias chain: pre-existing aliases pointing at `from`
                // must re-point onto `to` in THIS plan, or they strand on a
                // now-aliased target and break single-hop resolution.
                for alias in ctx.aliases_targeting(from_slug) {
                    plan.push(RefineIntent::CloseAlias {
                        alias: alias.clone(),
                        canonical: from_slug.clone(),
                    });
                    plan.push(RefineIntent::OpenAlias {
                        alias: alias.clone(),
                        canonical: to_slug.clone(),
                    });
                    plan.push(RefineIntent::OpenAliasEdge {
                        alias: alias.clone(),
                        canonical: to_slug.clone(),
                    });
                }
                // One-canonical: supersede `from`, leave the alias redirect.
                plan.push(RefineIntent::CloseConcept {
                    slug: from_slug.clone(),
                });
                plan.push(RefineIntent::OpenAlias {
                    alias: from_slug.clone(),
                    canonical: to_slug.clone(),
                });
                plan.push(RefineIntent::OpenAliasEdge {
                    alias: from_slug.clone(),
                    canonical: to_slug.clone(),
                });
                Ok(plan)
            }
            RefineOp::Split {
                source_slug,
                targets,
            } => {
                ctx.require_known(source_slug)?;
                let mut plan = Vec::new();
                let mut assigned: BTreeSet<NodeId> = BTreeSet::new();
                for (member, target) in targets {
                    // Reject a member re-pointed back onto its own source:
                    // `is_member(member, source)` is already true so the
                    // OpenExpresses is skipped, leaving a lone CloseExpresses =
                    // SILENT membership deletion. Same guard as Merge/Repoint.
                    if target == source_slug {
                        return Err(RefineError::SelfReference {
                            slug: source_slug.clone(),
                        });
                    }
                    ctx.require_known(target)?;
                    if !ctx.is_member(member, source_slug) {
                        return Err(RefineError::MemberNotInSource {
                            member: member.clone(),
                            slug: source_slug.clone(),
                        });
                    }
                    // Reject a member assigned twice — else its source
                    // `expresses` edge would close twice in one plan.
                    if !assigned.insert(member.clone()) {
                        return Err(RefineError::DuplicateMember {
                            member: member.clone(),
                        });
                    }
                    plan.push(RefineIntent::CloseExpresses {
                        member: member.clone(),
                        concept: source_slug.clone(),
                    });
                    // Skip re-opening a target edge the member already has.
                    if !ctx.is_member(member, target) {
                        plan.push(RefineIntent::OpenExpresses {
                            member: member.clone(),
                            concept: target.clone(),
                        });
                    }
                }
                Ok(plan)
            }
            RefineOp::Repoint {
                member_id,
                from_slug,
                to_slug,
            } => {
                if from_slug == to_slug {
                    return Err(RefineError::SelfReference {
                        slug: from_slug.clone(),
                    });
                }
                ctx.require_known(from_slug)?;
                ctx.require_known(to_slug)?;
                if !ctx.is_member(member_id, from_slug) {
                    return Err(RefineError::MemberNotInSource {
                        member: member_id.clone(),
                        slug: from_slug.clone(),
                    });
                }
                let mut plan = vec![RefineIntent::CloseExpresses {
                    member: member_id.clone(),
                    concept: from_slug.clone(),
                }];
                // Skip re-opening a target edge the member already has.
                if !ctx.is_member(member_id, to_slug) {
                    plan.push(RefineIntent::OpenExpresses {
                        member: member_id.clone(),
                        concept: to_slug.clone(),
                    });
                }
                Ok(plan)
            }
            RefineOp::Prune { slug } => {
                ctx.require_known(slug)?;
                let count = ctx.members_of(slug).count();
                if count > 0 {
                    return Err(RefineError::ConceptHasMembers {
                        slug: slug.clone(),
                        count,
                    });
                }
                // Refuse to strand live aliases: closing a canonical that
                // aliases still redirect to breaks resolve-onto-canonical.
                // Caller must merge/repoint those aliases first (fail-loud).
                let dangling: Vec<ConceptSlug> = ctx.aliases_targeting(slug).cloned().collect();
                if !dangling.is_empty() {
                    return Err(RefineError::ConceptHasAliases {
                        slug: slug.clone(),
                        aliases: dangling,
                    });
                }
                // Window-close, NEVER delete (§3.1.2 time-travel keeps history).
                Ok(vec![RefineIntent::CloseConcept { slug: slug.clone() }])
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use hylla_model::{ArtifactRef, NodeIdBuilder};
    use pretty_assertions::assert_eq;

    use super::*;

    fn member(seg: &str) -> NodeId {
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
        NodeIdBuilder::new(&artifact).segment(seg).build()
    }

    fn slug(name: &str) -> ConceptSlug {
        ConceptSlug::derive(name)
    }

    fn ctx(expresses: Vec<(NodeId, ConceptSlug)>, known: &[&str]) -> RefineContext {
        RefineContext {
            expresses,
            known_slugs: known.iter().map(|s| slug(s)).collect(),
            aliases: Vec::new(),
        }
    }

    #[test]
    fn merge_repoints_members_leaves_alias_and_one_canonical() {
        // Acceptance #1: a's expresses-repoint intents + ConceptAlias(a)->b +
        // one-canonical (CloseConcept a).
        let a = slug("Binary Search");
        let b = slug("Bisection Method");
        let m = member("fn_bsearch");
        let plan = RefineOp::Merge {
            from_slug: a.clone(),
            to_slug: b.clone(),
        }
        .compile(&ctx(
            vec![(m.clone(), a.clone())],
            &["Binary Search", "Bisection Method"],
        ))
        .unwrap();

        assert_eq!(
            plan,
            vec![
                RefineIntent::CloseExpresses {
                    member: m.clone(),
                    concept: a.clone(),
                },
                RefineIntent::OpenExpresses {
                    member: m.clone(),
                    concept: b.clone(),
                },
                RefineIntent::CloseConcept { slug: a.clone() },
                RefineIntent::OpenAlias {
                    alias: a.clone(),
                    canonical: b.clone(),
                },
                RefineIntent::OpenAliasEdge {
                    alias: a,
                    canonical: b,
                },
            ]
        );
    }

    #[test]
    fn split_member_not_edged_through_source_fails_loud_never_extracts() {
        // Acceptance #2: a member not edged through the source is a typed fail,
        // NOT a fresh-member extraction.
        let src = slug("Search");
        let tgt = slug("Sorting");
        let stranger = member("fn_unrelated");
        let err = RefineOp::Split {
            source_slug: src.clone(),
            targets: vec![(stranger.clone(), tgt)],
        }
        .compile(&ctx(Vec::new(), &["Search", "Sorting"]))
        .unwrap_err();
        assert_eq!(
            err,
            RefineError::MemberNotInSource {
                member: stranger,
                slug: src,
            }
        );
    }

    #[test]
    fn split_repoints_only_already_present_members() {
        let src = slug("Search");
        let tgt = slug("Sorting");
        let m = member("fn_qsort");
        let plan = RefineOp::Split {
            source_slug: src.clone(),
            targets: vec![(m.clone(), tgt.clone())],
        }
        .compile(&ctx(vec![(m.clone(), src.clone())], &["Search", "Sorting"]))
        .unwrap();
        assert_eq!(
            plan,
            vec![
                RefineIntent::CloseExpresses {
                    member: m.clone(),
                    concept: src,
                },
                RefineIntent::OpenExpresses {
                    member: m,
                    concept: tgt,
                },
            ]
        );
    }

    #[test]
    fn prune_zero_member_is_a_window_close_never_a_delete() {
        // Acceptance #3: zero-member prune = single CloseConcept intent.
        let s = slug("Obsolete");
        let plan = RefineOp::Prune { slug: s.clone() }
            .compile(&ctx(Vec::new(), &["Obsolete"]))
            .unwrap();
        assert_eq!(plan, vec![RefineIntent::CloseConcept { slug: s }]);
    }

    #[test]
    fn prune_with_members_fails_loud() {
        let s = slug("Populated");
        let m = member("fn_x");
        let err = RefineOp::Prune { slug: s.clone() }
            .compile(&ctx(vec![(m, s.clone())], &["Populated"]))
            .unwrap_err();
        assert_eq!(err, RefineError::ConceptHasMembers { slug: s, count: 1 });
    }

    #[test]
    fn unknown_slug_is_a_typed_error_never_silent() {
        // Acceptance #4: an op naming an absent concept fails loud.
        let err = RefineOp::Merge {
            from_slug: slug("Ghost"),
            to_slug: slug("Real"),
        }
        .compile(&ctx(Vec::new(), &["Real"]))
        .unwrap_err();
        assert_eq!(
            err,
            RefineError::UnknownSlug {
                slug: slug("Ghost")
            }
        );
    }

    #[test]
    fn repoint_of_non_member_edge_is_a_typed_error() {
        // Acceptance #4 (edge form): the expresses edge does not exist.
        let from = slug("A");
        let to = slug("B");
        let m = member("fn_m");
        let err = RefineOp::Repoint {
            member_id: m.clone(),
            from_slug: from.clone(),
            to_slug: to,
        }
        .compile(&ctx(Vec::new(), &["A", "B"]))
        .unwrap_err();
        assert_eq!(
            err,
            RefineError::MemberNotInSource {
                member: m,
                slug: from,
            }
        );
    }

    #[test]
    fn merge_away_an_alias_target_repoints_the_pre_existing_alias() {
        // Finding-1 regression (stale-alias chain): after Merge(a->b), alias
        // `a` points at `b`. Merging b->c must re-point `a` onto `c` in THIS
        // plan, or resolve_through_alias(a) strands on the now-aliased `b`.
        let a = slug("Alpha");
        let b = slug("Beta");
        let c = slug("Gamma");
        let mut cx = ctx(Vec::new(), &["Beta", "Gamma"]);
        cx.aliases = vec![(a.clone(), b.clone())];
        let plan = RefineOp::Merge {
            from_slug: b.clone(),
            to_slug: c.clone(),
        }
        .compile(&cx)
        .unwrap();
        assert_eq!(
            plan,
            vec![
                // pre-existing alias a->b re-pointed onto c FIRST
                RefineIntent::CloseAlias {
                    alias: a.clone(),
                    canonical: b.clone(),
                },
                RefineIntent::OpenAlias {
                    alias: a.clone(),
                    canonical: c.clone(),
                },
                RefineIntent::OpenAliasEdge {
                    alias: a,
                    canonical: c.clone(),
                },
                // then b superseded onto c
                RefineIntent::CloseConcept { slug: b.clone() },
                RefineIntent::OpenAlias {
                    alias: b.clone(),
                    canonical: c.clone(),
                },
                RefineIntent::OpenAliasEdge {
                    alias: b,
                    canonical: c,
                },
            ]
        );
    }

    #[test]
    fn merge_member_already_expressing_target_never_opens_a_duplicate_edge() {
        // Finding-2(b) regression: a member expressing BOTH from and to must
        // only close the from-edge — never re-open a duplicate of the live
        // to-edge.
        let a = slug("Search");
        let b = slug("Sorting");
        let m = member("fn_dual");
        let plan = RefineOp::Merge {
            from_slug: a.clone(),
            to_slug: b.clone(),
        }
        .compile(&ctx(
            vec![(m.clone(), a.clone()), (m.clone(), b.clone())],
            &["Search", "Sorting"],
        ))
        .unwrap();
        assert_eq!(
            plan,
            vec![
                RefineIntent::CloseExpresses {
                    member: m,
                    concept: a.clone(),
                },
                RefineIntent::CloseConcept { slug: a.clone() },
                RefineIntent::OpenAlias {
                    alias: a.clone(),
                    canonical: b.clone(),
                },
                RefineIntent::OpenAliasEdge {
                    alias: a,
                    canonical: b,
                },
            ]
        );
    }

    #[test]
    fn split_assigning_a_member_twice_fails_loud_never_double_closes() {
        // Finding-2(a) regression: duplicate (member,target) rows would close
        // the same source edge twice; reject instead.
        let src = slug("Search");
        let tgt = slug("Sorting");
        let m = member("fn_qsort");
        let err = RefineOp::Split {
            source_slug: src.clone(),
            targets: vec![(m.clone(), tgt.clone()), (m.clone(), tgt)],
        }
        .compile(&ctx(vec![(m.clone(), src.clone())], &["Search", "Sorting"]))
        .unwrap_err();
        assert_eq!(err, RefineError::DuplicateMember { member: m });
    }

    #[test]
    fn split_target_equals_source_is_a_typed_error_never_a_lone_close() {
        // Fix-1 regression: Split{member -> source} would compile to a lone
        // CloseExpresses (re-open skipped because member already expresses the
        // source) = SILENT membership deletion. Must fail loud, same guard
        // class as Merge/Repoint SelfReference.
        let src = slug("Search");
        let m = member("fn_qsort");
        let err = RefineOp::Split {
            source_slug: src.clone(),
            targets: vec![(m.clone(), src.clone())],
        }
        .compile(&ctx(vec![(m, src.clone())], &["Search"]))
        .unwrap_err();
        assert_eq!(err, RefineError::SelfReference { slug: src });
    }

    #[test]
    fn prune_of_a_concept_with_live_aliases_fails_loud_never_strands_them() {
        // Fix-2 regression: pruning a zero-member concept that live aliases
        // still target would close the canonical and strand the aliases,
        // breaking resolve-onto-canonical. Refuse; name the stranded aliases.
        let canon = slug("Beta");
        let a = slug("Alpha");
        let mut cx = ctx(Vec::new(), &["Beta"]);
        cx.aliases = vec![(a.clone(), canon.clone())];
        let err = RefineOp::Prune {
            slug: canon.clone(),
        }
        .compile(&cx)
        .unwrap_err();
        assert_eq!(
            err,
            RefineError::ConceptHasAliases {
                slug: canon,
                aliases: vec![a],
            }
        );
    }

    #[test]
    fn merge_onto_self_is_a_typed_error() {
        let s = slug("Same");
        let err = RefineOp::Merge {
            from_slug: s.clone(),
            to_slug: s.clone(),
        }
        .compile(&ctx(Vec::new(), &["Same"]))
        .unwrap_err();
        assert_eq!(err, RefineError::SelfReference { slug: s });
    }
}
