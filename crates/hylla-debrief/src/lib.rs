//! Debrief graph-pull primitive for Hylla (SPEC §1.1.20).
//!
//! Hylla is a deterministic PROVIDER, never an agent harness: a debrief
//! returns a bounded [`group::GraphGroup`], any [`Finding`]s observed while
//! building it, a set of deterministic [`suggest::SuggestedNext`]
//! candidates, and an `unknowns` list of gaps the caller should be aware of
//! — and, load-bearingly, NOTHING that looks like a verdict or a decision.
//! The consuming agent harness decides what any of this means; this crate
//! only ever hands back facts about the graph it walked.
//!
//! This module wires the other four together: [`recipe::Recipe`] (the TOML
//! policy), [`scope::ScopeProvider`] (key -> concrete `Scope`, no hardcoded
//! switch), [`group::build_graph_group`] (the bounded BFS), and
//! [`suggest::suggest_next`] (the deterministic boundary candidates).

pub mod group;
pub mod recipe;
pub mod scope;
pub mod suggest;

use hylla_model::NodeId;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use group::{GraphGroup, GraphSource, build_graph_group};
pub use recipe::{Recipe, RecipeError};
pub use scope::{ScopeError, ScopeProvider, ScopeRegistry};
pub use suggest::{SuggestedNext, suggest_next};

/// One observation surfaced while building a debrief group.
///
/// Deliberately minimal (a typed placeholder, not a raw `String`) pending
/// this crate depending on `hylla-findings`' richer, SARIF-backed `Finding`
/// in a later wave — kept as its own type now so wiring that in later is a
/// field-shape change inside `DebriefResult`, not a new field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// A human-readable observation (e.g. "seed node has no outgoing
    /// edges").
    pub message: String,
}

/// The result of one debrief run: a graph-group + findings + suggested next
/// steps + unknowns — and, by construction, no verdict or decision field.
/// Every field is `pub` and there is no accessor that could hide one, so a
/// caller destructuring this type (as this crate's own tests do) is proof
/// by exhaustive pattern match that this is everything it carries.
#[derive(Debug, Clone, PartialEq)]
pub struct DebriefResult {
    /// The bounded graph pull this debrief performed.
    pub group: GraphGroup,
    /// Observations surfaced while building `group`.
    pub findings: Vec<Finding>,
    /// Deterministic candidates for a follow-up debrief, computed from
    /// `group`'s boundary.
    pub suggested_next: Vec<SuggestedNext>,
    /// Free-text gaps the caller should know about (e.g. the walk was
    /// truncated) — never a substitute for `group.truncated`, which stays
    /// the authoritative machine-checkable signal; this is the
    /// human/agent-readable narration of it.
    pub unknowns: Vec<String>,
}

/// Errors running a debrief end to end.
#[derive(Debug, Error)]
pub enum DebriefError<E: std::error::Error + Send + Sync + 'static> {
    /// The recipe failed to parse or validate.
    #[error("recipe error: {0}")]
    Recipe(#[from] RecipeError),
    /// `recipe.scope_key` did not resolve to a concrete scope.
    #[error("scope resolution error: {0}")]
    Scope(#[from] ScopeError),
    /// The underlying [`GraphSource`] failed while walking the graph.
    #[error("graph source error: {0}")]
    Source(E),
}

/// Runs `recipe` against `source`, resolving its scope via `scopes` and
/// walking breadth-first from `seeds`.
///
/// `seeds` come from the caller (typically a prior `hylla_search` result)
/// rather than the recipe itself — see [`Recipe`]'s doc for why a recipe
/// carries policy, not identity.
///
/// # Errors
/// See [`DebriefError`]'s variants.
pub async fn run_debrief<S: GraphSource>(
    source: &S,
    scopes: &dyn ScopeProvider,
    recipe: &Recipe,
    seeds: &[NodeId],
) -> Result<DebriefResult, DebriefError<S::Error>> {
    let scope = scopes.resolve(&recipe.scope_key)?;
    let bound = recipe.bound();

    let group = build_graph_group(source, &scope, seeds, bound, &recipe.edge_kinds)
        .await
        .map_err(DebriefError::Source)?;

    let mut unknowns = Vec::new();
    if group.truncated {
        unknowns.push(format!(
            "graph group truncated at bound={} — more reachable nodes exist beyond this debrief's walk",
            bound.get()
        ));
    }

    let suggested_next = suggest_next(&group);

    Ok(DebriefResult {
        group,
        findings: Vec::new(),
        suggested_next,
        unknowns,
    })
}

#[cfg(test)]
mod tests {
    use std::num::NonZeroU32 as NZU32;

    use futures::TryStreamExt;
    use hylla_model::{ArtifactRef, EdgeQuery, NodeIdBuilder, Scope};
    use hylla_storage_libsql::LibsqlStorage;
    use hylla_test_support::fixtures::{make_changeset, make_node};
    use pretty_assertions::assert_eq;

    use super::*;

    /// Real, in-process (no Docker) libsql-backed `GraphSource` — this is
    /// what wires `LibsqlStorage`'s own real `edges` read into
    /// `build_graph_group`'s port, proving the debrief flow against a real
    /// storage backend rather than a hand-rolled fixture graph.
    impl GraphSource for LibsqlStorage {
        type Error = hylla_storage_libsql::LibsqlError;

        async fn outgoing_edges(
            &self,
            scope: &Scope,
            id: &NodeId,
        ) -> Result<Vec<hylla_model::Edge>, Self::Error> {
            self.edges(EdgeQuery {
                scope: Some(scope.clone()),
                from: Some(id.clone()),
                ..Default::default()
            })
            .try_collect()
            .await
        }
    }

    async fn seeded_store() -> (LibsqlStorage, ArtifactRef) {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();

        let a = make_node(&artifact, "a", 1);
        let b = make_node(&artifact, "b", 1);
        let mut cs = make_changeset(
            Scope::Artifact(artifact.clone()),
            vec![a.clone(), b.clone()],
        );
        cs.edges = vec![hylla_model::Edge {
            from: a.core.id.clone(),
            to: b.core.id.clone(),
            edge_family: hylla_model::EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: hylla_model::ConfidenceTier::Extracted,
            version: hylla_model::SnapshotWindow::open(hylla_model::Snapshot::new(1)),
        }];
        storage.apply(cs).await.expect("apply");

        (storage, artifact)
    }

    fn recipe_toml() -> &'static str {
        r#"
        name = "trace-imports"
        scope_key = "primary"
        edge_kinds = ["imports"]
        bound = 1
        "#
    }

    #[tokio::test]
    async fn run_debrief_against_real_storage_reports_truncation_and_a_suggestion() {
        let (storage, artifact) = seeded_store().await;
        let recipe = Recipe::from_toml(recipe_toml()).expect("recipe");

        let mut scopes = ScopeRegistry::new();
        scopes.register("primary", Scope::Artifact(artifact.clone()));

        let seed = NodeIdBuilder::new(&artifact).segment("a").build();
        let result = run_debrief(&storage, &scopes, &recipe, std::slice::from_ref(&seed))
            .await
            .expect("run_debrief");

        // Destructuring proves at compile time this type carries exactly
        // these four fields — no verdict/decision field exists to omit.
        let DebriefResult {
            group,
            findings,
            suggested_next,
            unknowns,
        } = result;

        assert_eq!(group.nodes, vec![seed]);
        assert!(group.truncated);
        assert!(findings.is_empty());
        assert_eq!(suggested_next.len(), 1);
        assert_eq!(suggested_next[0].via_edge_kind, "imports");
        assert_eq!(unknowns.len(), 1);
        assert!(unknowns[0].contains("truncated at bound=1"));
    }

    #[tokio::test]
    async fn unresolvable_scope_key_is_a_typed_error() {
        let (storage, _artifact) = seeded_store().await;
        let recipe = Recipe::from_toml(recipe_toml()).expect("recipe");
        let scopes = ScopeRegistry::new(); // nothing registered

        let err = run_debrief(&storage, &scopes, &recipe, &[])
            .await
            .unwrap_err();
        assert!(matches!(err, DebriefError::Scope(_)));
    }

    #[test]
    fn bound_type_stays_non_zero_end_to_end() {
        // Compile-time proof that `Recipe::bound` and `GraphGroup::bound`
        // stay in the NonZeroU32 domain rather than degrading to a plain
        // u32 anywhere along the way.
        let recipe = Recipe::from_toml(recipe_toml()).unwrap();
        let _bound: NZU32 = recipe.bound();
    }
}
