//! Skill graph-pull primitive for Hylla (SPEC §1.1.20).
//!
//! Hylla is a deterministic PROVIDER, never an agent harness: a skill
//! returns a bounded [`group::GraphGroup`], any [`Finding`]s observed while
//! building it, a set of deterministic [`suggest::SuggestedNext`]
//! candidates, and an `unknowns` list of gaps the caller should be aware of
//! — and, load-bearingly, NOTHING that looks like a verdict or a decision.
//! The consuming agent harness decides what any of this means; this crate
//! only ever hands back facts about the graph it walked.
//!
//! This module wires the other four together: [`skilldef::SkillDef`] (the TOML
//! policy), [`scope::ScopeProvider`] (key -> concrete `Scope`, no hardcoded
//! switch), [`group::build_graph_group`] (the bounded BFS), and
//! [`suggest::suggest_next`] (the deterministic boundary candidates).

pub mod group;
pub mod scope;
pub mod skilldef;
pub mod suggest;

use hylla_model::{NodeId, SnapshotPredicate};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use group::{GraphGroup, GraphSource, build_graph_group};
pub use scope::{ScopeError, ScopeProvider, ScopeRegistry};
pub use skilldef::{SkillDef, SkillDefError};
pub use suggest::{SuggestedNext, suggest_next};

/// One observation surfaced while building a skill group.
///
/// Deliberately minimal (a typed placeholder, not a raw `String`) pending
/// this crate depending on `hylla-findings`' richer, SARIF-backed `Finding`
/// in a later wave — kept as its own type now so wiring that in later is a
/// field-shape change inside `SkillResult`, not a new field.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// A human-readable observation (e.g. "seed node has no outgoing
    /// edges").
    pub message: String,
}

/// The result of one skill run: a graph-group + findings + suggested next
/// steps + unknowns — and, by construction, no verdict or decision field.
/// Every field is `pub` and there is no accessor that could hide one, so a
/// caller destructuring this type (as this crate's own tests do) is proof
/// by exhaustive pattern match that this is everything it carries.
#[derive(Debug, Clone, PartialEq)]
pub struct SkillResult {
    /// The bounded graph pull this skill performed.
    pub group: GraphGroup,
    /// Observations surfaced while building `group`.
    pub findings: Vec<Finding>,
    /// Deterministic candidates for a follow-up skill, computed from
    /// `group`'s boundary.
    pub suggested_next: Vec<SuggestedNext>,
    /// Free-text gaps the caller should know about (e.g. the walk was
    /// truncated) — never a substitute for `group.truncated`, which stays
    /// the authoritative machine-checkable signal; this is the
    /// human/agent-readable narration of it.
    pub unknowns: Vec<String>,
}

/// Errors running a skill end to end.
#[derive(Debug, Error)]
pub enum SkillError<E: std::error::Error + Send + Sync + 'static> {
    /// The skill def failed to parse or validate.
    #[error("skill definition error: {0}")]
    SkillDef(#[from] SkillDefError),
    /// `skill_def.scope_key` did not resolve to a concrete scope.
    #[error("scope resolution error: {0}")]
    Scope(#[from] ScopeError),
    /// The underlying [`GraphSource`] failed while walking the graph.
    #[error("graph source error: {0}")]
    Source(E),
}

/// Runs `skill_def` against `source`, resolving its scope via `scopes` and
/// walking breadth-first from `seeds` AS OF the temporal pin `at`.
///
/// `seeds` come from the caller (typically a prior `hylla_search` result)
/// rather than the skill def itself — see [`SkillDef`]'s doc for why a skill
/// def carries policy, not identity.
///
/// `at` is the resolved authority pin (SPEC §14.1): the MCP tool passes the
/// snapshot its call-authority resolves to, so EVERY edge the walk traverses
/// is bounded to that snapshot — a pin-N skill cannot reach a node an N+1
/// edge would add. `None` = HEAD (the unbounded/manual CLI path).
///
/// # Errors
/// See [`SkillError`]'s variants.
pub async fn run_skill<S: GraphSource>(
    source: &S,
    scopes: &dyn ScopeProvider,
    skill_def: &SkillDef,
    seeds: &[NodeId],
    at: Option<SnapshotPredicate>,
) -> Result<SkillResult, SkillError<S::Error>> {
    let scope = scopes.resolve(&skill_def.scope_key)?;
    let bound = skill_def.bound();

    let group = build_graph_group(source, &scope, seeds, bound, &skill_def.edge_kinds, at)
        .await
        .map_err(SkillError::Source)?;

    let mut unknowns = Vec::new();
    if group.truncated {
        unknowns.push(format!(
            "graph group truncated at bound={} — more reachable nodes exist beyond this skill's walk",
            bound.get()
        ));
    }

    let suggested_next = suggest_next(&group);

    Ok(SkillResult {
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
    use hylla_model::{
        ArtifactRef, ConfidenceTier, Edge, EdgeFamily, EdgeQuery, NodeIdBuilder, Scope, Snapshot,
        SnapshotWindow,
    };
    use hylla_storage_libsql::LibsqlStorage;
    use hylla_test_support::fixtures::{make_changeset, make_node};
    use pretty_assertions::assert_eq;

    use super::*;

    /// Real, in-process (no Docker) libsql-backed `GraphSource` — this is
    /// what wires `LibsqlStorage`'s own real `edges` read into
    /// `build_graph_group`'s port, proving the skill flow against a real
    /// storage backend rather than a hand-rolled fixture graph.
    impl GraphSource for LibsqlStorage {
        type Error = hylla_storage_libsql::LibsqlError;

        async fn outgoing_edges(
            &self,
            scope: &Scope,
            id: &NodeId,
            at: Option<SnapshotPredicate>,
        ) -> Result<Vec<hylla_model::Edge>, Self::Error> {
            self.edges(EdgeQuery {
                scope: Some(scope.clone()),
                from: Some(id.clone()),
                snapshot: at,
                ..Default::default()
            })
            .try_collect()
            .await
        }

        async fn node_exists_at(
            &self,
            scope: &Scope,
            id: &NodeId,
            at: Option<SnapshotPredicate>,
        ) -> Result<bool, Self::Error> {
            // Point-read via the snapshot-honoring `nodes` stream (no id filter
            // on it) — mirrors `read_node_at`. A committed pin (`Some`) skips
            // working-band rows; HEAD (`None`) counts them, like `get_node`.
            let skip_working = at.is_some();
            let mut stream = self.nodes(hylla_model::NodeQuery {
                scope: Some(scope.clone()),
                snapshot: at,
                ..Default::default()
            });
            while let Some(node) = stream.try_next().await? {
                if &node.core.id == id && !(skip_working && node.version.version_start.is_working())
                {
                    return Ok(true);
                }
            }
            Ok(false)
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
            veracity: None,
            version: hylla_model::SnapshotWindow::open(hylla_model::Snapshot::new(1)),
        }];
        storage.apply(cs).await.expect("apply");

        (storage, artifact)
    }

    /// A node opened at COMMITTED band `band` (scaled `band*SCALE`), so an
    /// `as_of committed(band)` pin and `@LATEST` resolve deterministically —
    /// unlike the unscaled `Snapshot::new` fixtures the HEAD-only tests use.
    fn committed_node(artifact: &ArtifactRef, segment: &str, band: i64) -> hylla_model::Node {
        make_node(
            artifact,
            segment,
            Snapshot::committed(band).unwrap().value(),
        )
    }

    /// An `imports` edge opened at committed `band`.
    fn imports_edge(
        artifact: &ArtifactRef,
        from: &hylla_model::Node,
        to: &hylla_model::Node,
        band: i64,
    ) -> Edge {
        Edge {
            from: from.core.id.clone(),
            to: to.core.id.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(Snapshot::committed(band).unwrap()),
        }
    }

    fn skill_def_toml() -> &'static str {
        r#"
        name = "trace-imports"
        scope_key = "primary"
        edge_kinds = ["imports"]
        bound = 1
        "#
    }

    #[tokio::test]
    async fn run_skill_against_real_storage_reports_truncation_and_a_suggestion() {
        let (storage, artifact) = seeded_store().await;
        let skill_def = SkillDef::from_toml(skill_def_toml()).expect("skill def");

        let mut scopes = ScopeRegistry::new();
        scopes.register("primary", Scope::Artifact(artifact.clone()));

        let seed = NodeIdBuilder::new(&artifact).segment("a").build();
        // HEAD read (`None`): the fixture seeds unscaled `Snapshot::new(1)` open
        // rows, so the current-window read sees them.
        let result = run_skill(
            &storage,
            &scopes,
            &skill_def,
            std::slice::from_ref(&seed),
            None,
        )
        .await
        .expect("run_skill");

        // Destructuring proves at compile time this type carries exactly
        // these four fields — no verdict/decision field exists to omit.
        let SkillResult {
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
        let skill_def = SkillDef::from_toml(skill_def_toml()).expect("skill def");
        let scopes = ScopeRegistry::new(); // nothing registered

        let err = run_skill(&storage, &scopes, &skill_def, &[], None)
            .await
            .unwrap_err();
        assert!(matches!(err, SkillError::Scope(_)));
    }

    /// Traversal-specific authority proof: a group built AS OF committed band 1
    /// excludes an edge (and its otherwise-reachable endpoint) minted at band 2.
    /// Real in-process libsql, forward-only per-band changesets — no mock.
    #[tokio::test]
    async fn traversal_at_pin_n_excludes_an_edge_added_at_n_plus_1() {
        let storage = LibsqlStorage::open_in_memory().await.expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let artifact = ArtifactRef::new("github.com/me/pinned", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());

        let a = committed_node(&artifact, "a", 1);
        let b = committed_node(&artifact, "b", 1);
        let c = committed_node(&artifact, "c", 2);

        // Band 1: a, b + edge a->b.
        let mut cs1 = make_changeset(scope.clone(), vec![a.clone(), b.clone()]);
        cs1.edges = vec![imports_edge(&artifact, &a, &b, 1)];
        storage.apply(cs1).await.expect("apply band 1");
        // Band 2: c + edge a->c (the N+1 edge).
        let mut cs2 = make_changeset(scope.clone(), vec![c.clone()]);
        cs2.edges = vec![imports_edge(&artifact, &a, &c, 2)];
        storage.apply(cs2).await.expect("apply band 2");

        let skill_def = SkillDef::from_toml(
            "name = \"trace-imports\"\nscope_key = \"primary\"\nedge_kinds = [\"imports\"]\nbound = 50\n",
        )
        .expect("skill def");
        let mut scopes = ScopeRegistry::new();
        scopes.register("primary", scope);
        let seed = a.core.id.clone();

        // Pinned at band 1: the band-2 edge a->c never traverses, so c is absent.
        let pinned = run_skill(
            &storage,
            &scopes,
            &skill_def,
            std::slice::from_ref(&seed),
            Some(SnapshotPredicate::at(Snapshot::committed(1).unwrap())),
        )
        .await
        .expect("run_skill at band 1");
        assert_eq!(
            pinned.group.nodes,
            vec![a.core.id.clone(), b.core.id.clone()],
            "band-1 pin sees only a,b — never the band-2 endpoint c"
        );
        assert!(
            !pinned.group.edges.iter().any(|e| e.to == c.core.id),
            "the band-2 edge a->c must not appear in a band-1 traversal"
        );

        // HEAD (`None`): the band-2 edge is now in-window, so c is reachable.
        let head = run_skill(
            &storage,
            &scopes,
            &skill_def,
            std::slice::from_ref(&seed),
            None,
        )
        .await
        .expect("run_skill at HEAD");
        assert_eq!(
            head.group.nodes,
            vec![a.core.id, b.core.id, c.core.id],
            "HEAD sees the band-2 edge's endpoint c too"
        );
    }

    #[test]
    fn bound_type_stays_non_zero_end_to_end() {
        // Compile-time proof that `SkillDef::bound` and `GraphGroup::bound`
        // stay in the NonZeroU32 domain rather than degrading to a plain
        // u32 anywhere along the way.
        let skill_def = SkillDef::from_toml(skill_def_toml()).unwrap();
        let _bound: NZU32 = skill_def.bound();
    }
}
