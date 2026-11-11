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

/// The cap on how many [`Finding`]s a single skill run may return (DL-56
/// token-bounded output, SPEC §1.1.22 NO SILENT CAPS).
///
/// A check-pack over a large corpus can emit thousands of findings; an
/// unbounded list would blow the MCP response token budget. When the collected
/// findings reach this cap the run STOPS collecting, truncates to exactly this
/// many, and records the truncation in [`SkillResult::unknowns`] — the same
/// "report, never silently drop" contract [`GraphGroup::truncated`] uses.
pub const MAX_SKILL_FINDINGS: usize = 256;

/// Where a [`Finding`] points on disk — the check's own source location,
/// mirrored into this crate so `hylla-skill` need not depend on
/// `hylla-findings` (provider-purity: a skill result is a plain data carrier).
///
/// Line/column are optional because a check may resolve a finding only to a
/// whole file, not a byte range within it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SourceLocation {
    /// Repo-relative path the finding points into.
    pub file_path: String,
    /// 1-based start line, when the check resolved one.
    pub start_line: Option<u32>,
    /// 1-based start column, when the check resolved one.
    pub start_column: Option<u32>,
}

/// One observation surfaced during a skill run — either a walk-time note or a
/// located, reason-carrying result from a composed graph-check (DL-56).
///
/// `reasons` + `source_location` make a check finding FALSIFIABLE (why it fired
/// and where to look), never a verdict — the consuming harness decides what it
/// means (provider-not-decider, §1.1.20). `message` is the one-line headline
/// (a check's rule id, or a plain walk observation); `check` names the check
/// that produced it (empty for a non-check observation) so a multi-check pack's
/// findings stay attributable.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Finding {
    /// A human-readable headline (e.g. a check's rule id, or "seed node has no
    /// outgoing edges").
    pub message: String,
    /// The name of the [`CheckRegistry`] check that produced this finding;
    /// empty for a non-check walk observation.
    #[serde(default)]
    pub check: String,
    /// Why the finding fired — falsifiable, one reason per line. Empty for a
    /// plain walk observation carrying only `message`.
    #[serde(default)]
    pub reasons: Vec<String>,
    /// Where the finding points, when the check resolved a location.
    #[serde(default)]
    pub source_location: Option<SourceLocation>,
}

/// Errors resolving/running a named check from a [`CheckRegistry`].
///
/// Separate from [`SkillError`]'s graph-source error: a check failure is a
/// distinct authority/config concern (unknown name, or the check's own graph
/// read failing) the run boundary must surface fail-loud, never fold into a
/// generic source error or silently drop.
#[derive(Debug, Error)]
pub enum CheckRunError {
    /// The skill def named a check no registry entry provides. Fail-loud at
    /// the RUN boundary (DL-56 FORK-B) — never a silent skip, so a typo'd or
    /// out-of-spawn check name is caught the moment it would have run.
    #[error("no registered check named `{name}`")]
    UnknownCheck {
        /// The unresolved check name.
        name: String,
    },
    /// The check resolved but failed while reading the graph.
    #[error("check `{name}` failed: {source}")]
    Failed {
        /// The check that failed.
        name: String,
        /// The underlying failure (typically a storage read error), boxed so
        /// this crate need not name any concrete backend error type.
        #[source]
        source: Box<dyn std::error::Error + Send + Sync + 'static>,
    },
}

/// The name→check lookup + run seam a skill's check-pack resolves against
/// (DL-56 FORK-A). A PORT trait: `hylla-skill` declares it provider-pure (no
/// dependency on `hylla-checks`), and a concrete registry (the MCP wiring's
/// `Tier2CheckRegistry`) supplies the actual `GraphCheck` impls. A real seam —
/// the tier-2 pack today, further packs planned.
///
/// Native `async fn` behind an `-> impl Future + Send` return (mirroring
/// [`GraphSource`]) so an implementor's storage read stays `Send` for the
/// outer skill future without this crate taking an `async-trait` dependency.
pub trait CheckRegistry: Send + Sync {
    /// True iff `name` resolves to a registered check.
    ///
    /// The PRE-VALIDATION probe [`run_skill_with_checks`] calls for EVERY
    /// `checks[]` name BEFORE it collects any findings: an unknown name fails
    /// loud [`CheckRunError::UnknownCheck`] up front, so the
    /// [`MAX_SKILL_FINDINGS`] cap can never MASK a later unknown check by
    /// short-circuiting the collection loop before that check would have run
    /// (DL-56 FORK-B hole). Cheap + side-effect-free (no graph read), unlike
    /// [`Self::run_check`].
    fn contains(&self, name: &str) -> bool;

    /// Runs the check named `name` over `scope`, returning its findings.
    ///
    /// # Errors
    /// [`CheckRunError::UnknownCheck`] when `name` is not registered (fail-loud,
    /// never a silent skip — FORK-B); [`CheckRunError::Failed`] when the check's
    /// own graph read fails.
    fn run_check(
        &self,
        name: &str,
        scope: &hylla_model::Scope,
    ) -> impl std::future::Future<Output = Result<Vec<Finding>, CheckRunError>> + Send;
}

/// A [`CheckRegistry`] with no registered checks: every lookup is a fail-loud
/// [`CheckRunError::UnknownCheck`].
///
/// Backs the no-checks [`run_skill`] convenience so a skill def that names a
/// check but is run WITHOUT a real registry (e.g. the manual CLI path) fails
/// loudly rather than silently skipping the check (FORK-B). A skill def with an
/// empty `checks` list never reaches this — [`run_skill`] stays byte-identical.
#[derive(Debug, Default, Clone, Copy)]
pub struct NoChecks;

impl CheckRegistry for NoChecks {
    fn contains(&self, _name: &str) -> bool {
        false
    }

    async fn run_check(
        &self,
        name: &str,
        _scope: &hylla_model::Scope,
    ) -> Result<Vec<Finding>, CheckRunError> {
        Err(CheckRunError::UnknownCheck {
            name: name.to_string(),
        })
    }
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
    /// A composed check (skill def `checks[]`) failed to resolve or run.
    #[error("check error: {0}")]
    Check(#[from] CheckRunError),
}

/// Runs `skill_def` against `source`, resolving its scope via `scopes` and
/// walking breadth-first from `seeds` AS OF the temporal pin `at`.
///
/// `seeds` come from the caller (typically a prior `hylla_search` result)
/// rather than the skill def itself — see [`SkillDef`]'s doc for why a skill
/// def carries policy, not identity.
///
/// `at` is the resolved authority pin (INV-201): the MCP tool passes the
/// snapshot its call-authority resolves to, so EVERY edge the walk traverses
/// is bounded to that snapshot — a pin-N skill cannot reach a node an N+1
/// edge would add. `None` = HEAD (the unbounded/manual CLI path).
///
/// This is the no-checks convenience: it delegates to
/// [`run_skill_with_checks`] with a [`NoChecks`] registry. A skill def with an
/// empty `checks` list is therefore byte-identical to the pre-DL-56 behavior;
/// a skill def that DOES name a check but is run through this (registry-less)
/// path fails loud with [`CheckRunError::UnknownCheck`] rather than silently
/// skipping it (FORK-B) — the manual CLI path that wants checks calls
/// [`run_skill_with_checks`] with a real registry.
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
    run_skill_with_checks(source, scopes, skill_def, seeds, at, &NoChecks).await
}

/// Runs `skill_def` AND its composed check-pack (`skill_def.checks`, DL-56),
/// resolving check names against `checks`.
///
/// The bounded pull is unchanged from [`run_skill`]; after it, each named check
/// runs against `checks` over the resolved scope and its findings are collected
/// into [`SkillResult::findings`] — ALONGSIDE the group + suggested_next, never
/// a verdict (§1.1.20). Fail-loud on an unknown/failed check (FORK-B). Findings
/// are token-bounded at [`MAX_SKILL_FINDINGS`]; hitting the cap truncates and is
/// REPORTED in `unknowns` (NO SILENT CAPS).
///
/// This function pushes NO unknown about the temporal point the checks read at:
/// `checks` is any [`CheckRegistry`], and only the registry's own crate knows
/// which store it hands each check. A caveat minted here would be a compiled
/// claim about a foreign implementation — false for one registry the moment it
/// is true for another. The registry's crate owns that disclosure.
///
/// # Errors
/// See [`SkillError`]'s variants ([`SkillError::Check`] for a check failure).
pub async fn run_skill_with_checks<S: GraphSource, R: CheckRegistry>(
    source: &S,
    scopes: &dyn ScopeProvider,
    skill_def: &SkillDef,
    seeds: &[NodeId],
    at: Option<SnapshotPredicate>,
    checks: &R,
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

    // FORK-B: validate EVERY named check up front, BEFORE collecting any
    // finding. An unknown name fails loud HERE — never masked by the
    // MAX_SKILL_FINDINGS cap short-circuiting the collection loop before a later
    // unknown check would have been reached (the latent FORK-B hole).
    for check_name in &skill_def.checks {
        if !checks.contains(check_name) {
            return Err(SkillError::Check(CheckRunError::UnknownCheck {
                name: check_name.clone(),
            }));
        }
    }

    let mut findings = Vec::new();
    let mut truncated_at: Option<usize> = None;
    for (i, check_name) in skill_def.checks.iter().enumerate() {
        let check_findings = checks.run_check(check_name, &scope).await?;
        let mut hit_cap = false;
        for finding in check_findings {
            if findings.len() >= MAX_SKILL_FINDINGS {
                hit_cap = true;
                break;
            }
            findings.push(finding);
        }
        if hit_cap {
            truncated_at = Some(i);
            break;
        }
    }
    if let Some(i) = truncated_at {
        // Name the checks that did NOT finish collecting (the capping one +
        // every later one that never ran) — the cap is REPORTED precisely, never
        // a vague "produced more" that hides which checks were cut short.
        let unrun: Vec<&str> = skill_def.checks[i..].iter().map(String::as_str).collect();
        unknowns.push(format!(
            "findings truncated at MAX_SKILL_FINDINGS={MAX_SKILL_FINDINGS}; checks not fully \
             collected: [{}] — re-run a narrower scope to see the rest",
            unrun.join(", ")
        ));
    }
    let suggested_next = suggest_next(&group);

    Ok(SkillResult {
        group,
        findings,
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
    use hylla_storage_sqlite::SqliteStorage;
    use hylla_test_support::fixtures::{make_changeset, make_node};
    use pretty_assertions::assert_eq;

    use super::*;

    /// Real, in-process (no Docker) SQLite-backed `GraphSource` — this is
    /// what wires `SqliteStorage`'s own real `edges` read into
    /// `build_graph_group`'s port, proving the skill flow against a real
    /// storage backend rather than a hand-rolled fixture graph.
    impl GraphSource for SqliteStorage {
        type Error = hylla_storage_sqlite::SqliteError;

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
            // on it). Storage owns the band rule, so existence is exactly
            // presence in the read at this pin.
            let mut stream = self.nodes(hylla_model::NodeQuery {
                scope: Some(scope.clone()),
                snapshot: at,
                ..Default::default()
            });
            while let Some(node) = stream.try_next().await? {
                if &node.core.id == id {
                    return Ok(true);
                }
            }
            Ok(false)
        }
    }

    async fn seeded_store() -> (SqliteStorage, ArtifactRef) {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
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
            span: None,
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
        edge_opened_at(artifact, from, to, Snapshot::committed(band).unwrap())
    }

    /// An `imports` edge opened at an ARBITRARY snapshot — the band-rule fixture
    /// needs legacy band-0 raw and scaled working starts `imports_edge` cannot
    /// spell.
    fn edge_opened_at(
        artifact: &ArtifactRef,
        from: &hylla_model::Node,
        to: &hylla_model::Node,
        version_start: Snapshot,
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
            span: None,
            axes: hylla_test_support::fixtures::fixture_axes(),
            version: SnapshotWindow::open(version_start),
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
    /// Real in-process SQLite, forward-only per-band changesets — no mock.
    #[tokio::test]
    async fn traversal_at_pin_n_excludes_an_edge_added_at_n_plus_1() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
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

    /// A `region_hash` anchor for the located working-overlay row.
    const REGION_HEX: &str = "ea797be75ac87c05";

    /// Whether the storage node read at `at` yields `id` — the reference answer
    /// [`GraphSource::node_exists_at`] must equal.
    async fn storage_has_node(
        storage: &SqliteStorage,
        scope: &Scope,
        id: &NodeId,
        at: Option<SnapshotPredicate>,
    ) -> bool {
        let mut rows = storage.nodes(hylla_model::NodeQuery {
            scope: Some(scope.clone()),
            snapshot: at,
            ..Default::default()
        });
        while let Some(row) = rows.try_next().await.expect("node row") {
            if &row.core.id == id {
                return true;
            }
        }
        false
    }

    /// The storage edge read at `at` — the reference answer
    /// [`GraphSource::outgoing_edges`] must equal.
    async fn storage_edges_from(
        storage: &SqliteStorage,
        scope: &Scope,
        id: &NodeId,
        at: Option<SnapshotPredicate>,
    ) -> Vec<Edge> {
        storage
            .edges(EdgeQuery {
                scope: Some(scope.clone()),
                from: Some(id.clone()),
                snapshot: at,
                ..Default::default()
            })
            .try_collect()
            .await
            .expect("edge rows")
    }

    /// Storage owns the band rule, so both [`GraphSource`] answers must equal the
    /// storage read at the SAME pin. Three fixture arms — legacy band-0 raw
    /// content, a committed row, and a scaled in-flight overlay opened through
    /// production `advance_working_set` — read at the working pin, the committed
    /// pin and HEAD, where the storage rule differs: the overlay resolves at its
    /// own working pin and at HEAD and is excluded at the committed pin, while
    /// legacy raw content is kept at every one of them.
    #[tokio::test]
    async fn graph_source_answers_exactly_what_the_storage_read_yields_at_each_pin() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let artifact = ArtifactRef::new("github.com/me/bands", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());

        // Legacy band-0 raw content (below SCALE, off a boundary). Applied first:
        // `apply` is forward-only per artifact+branch.
        let legacy_src = make_node(&artifact, "legacysrc", 7);
        let legacy_dst = make_node(&artifact, "legacydst", 7);
        let mut legacy =
            make_changeset(scope.clone(), vec![legacy_src.clone(), legacy_dst.clone()]);
        legacy.edges = vec![edge_opened_at(
            &artifact,
            &legacy_src,
            &legacy_dst,
            Snapshot::new(7),
        )];
        storage.apply(legacy).await.expect("apply legacy");

        let a = committed_node(&artifact, "a", 1);
        let b = committed_node(&artifact, "b", 1);
        let mut committed = make_changeset(scope.clone(), vec![a.clone(), b.clone()]);
        committed.edges = vec![imports_edge(&artifact, &a, &b, 1)];
        storage.apply(committed).await.expect("apply committed");

        // What ANOTHER session holds in flight: a fresh working node plus an edge
        // reaching it, both minted through the production working-band leg at the
        // artifact's session band.
        let working = Snapshot::working(1, 1).unwrap();
        let w = hylla_test_support::fixtures::make_located_node(
            &artifact,
            "w",
            working.value(),
            REGION_HEX,
        );
        storage
            .advance_working_set(vec![
                hylla_storage::WorkingSetOp::Open(hylla_storage::WorkingOpen {
                    position: hylla_test_support::fixtures::fixture_position(),
                    node: w.clone(),
                }),
                hylla_storage::WorkingSetOp::EdgeOpen(hylla_storage::WorkingEdgeOpen {
                    position: hylla_test_support::fixtures::fixture_position(),
                    edge: edge_opened_at(&artifact, &a, &w, working),
                }),
            ])
            .await
            .expect("advance working set");

        let committed_pin = SnapshotPredicate::at(Snapshot::committed(1).unwrap());
        let working_pin = SnapshotPredicate::at(working);
        // Positive control on the fixture itself: without these the three arms
        // could agree everywhere and the equality below would hold vacuously.
        assert!(
            storage_has_node(&storage, &scope, &w.core.id, Some(working_pin)).await,
            "the overlay must resolve at its own working pin"
        );
        assert!(
            !storage_has_node(&storage, &scope, &w.core.id, Some(committed_pin)).await,
            "the overlay must be excluded at the committed pin"
        );
        assert!(
            storage_has_node(&storage, &scope, &legacy_src.core.id, Some(committed_pin)).await,
            "legacy band-0 raw content must survive the committed pin"
        );

        for (label, at) in [
            ("working pin", Some(working_pin)),
            ("committed pin", Some(committed_pin)),
            ("HEAD", None),
        ] {
            for id in [&a.core.id, &w.core.id, &legacy_src.core.id] {
                assert_eq!(
                    GraphSource::node_exists_at(&storage, &scope, id, at)
                        .await
                        .expect("node_exists_at"),
                    storage_has_node(&storage, &scope, id, at).await,
                    "at the {label}, node_exists_at must equal the storage node read for {id}"
                );
                assert_eq!(
                    GraphSource::outgoing_edges(&storage, &scope, id, at)
                        .await
                        .expect("outgoing_edges"),
                    storage_edges_from(&storage, &scope, id, at).await,
                    "at the {label}, outgoing_edges must equal the storage edge read for {id}"
                );
            }
        }
    }

    /// A real-data check provider (not a behavioral storage mock): it answers
    /// `run_check` by name from a fixed table, so tests can drive the
    /// composition/cap/fail-loud paths deterministically. The real S3a-check
    /// integration lives in `hylla-mcp` over real SQLite.
    struct TableChecks {
        /// `check name -> the findings it emits`.
        by_name: std::collections::HashMap<String, Vec<Finding>>,
    }

    impl CheckRegistry for TableChecks {
        fn contains(&self, name: &str) -> bool {
            self.by_name.contains_key(name)
        }

        async fn run_check(
            &self,
            name: &str,
            _scope: &Scope,
        ) -> Result<Vec<Finding>, CheckRunError> {
            self.by_name
                .get(name)
                .cloned()
                .ok_or_else(|| CheckRunError::UnknownCheck {
                    name: name.to_string(),
                })
        }
    }

    fn located(check: &str, reason: &str) -> Finding {
        Finding {
            message: check.to_string(),
            check: check.to_string(),
            reasons: vec![reason.to_string()],
            source_location: Some(SourceLocation {
                file_path: "src/lib.rs".to_string(),
                start_line: Some(7),
                start_column: Some(3),
            }),
        }
    }

    fn skill_def_with_checks(checks: &str) -> SkillDef {
        SkillDef::from_toml(&format!(
            "name = \"audit\"\nscope_key = \"primary\"\nedge_kinds = [\"imports\"]\nbound = 50\nchecks = [{checks}]\n"
        ))
        .expect("skill def")
    }

    #[tokio::test]
    async fn check_pack_findings_carry_reasons_and_location_alongside_group() {
        let (storage, artifact) = seeded_store().await;
        let mut scopes = ScopeRegistry::new();
        scopes.register("primary", Scope::Artifact(artifact.clone()));
        let skill_def = skill_def_with_checks("\"tier2.resource-acquire-without-release\"");
        let mut by_name = std::collections::HashMap::new();
        by_name.insert(
            "tier2.resource-acquire-without-release".to_string(),
            vec![located(
                "tier2.resource-acquire-without-release",
                "acquisition with no release sibling",
            )],
        );
        let checks = TableChecks { by_name };
        let seed = NodeIdBuilder::new(&artifact).segment("a").build();

        let result = run_skill_with_checks(
            &storage,
            &scopes,
            &skill_def,
            std::slice::from_ref(&seed),
            None,
            &checks,
        )
        .await
        .expect("run");

        // Findings ride ALONGSIDE the group + suggested_next, carrying reasons +
        // location — and the type still has no verdict/decision field.
        let SkillResult {
            group,
            findings,
            suggested_next: _,
            unknowns: _,
        } = &result;
        assert!(!group.nodes.is_empty());
        assert_eq!(findings.len(), 1);
        assert_eq!(findings[0].check, "tier2.resource-acquire-without-release");
        assert_eq!(findings[0].reasons.len(), 1);
        assert_eq!(
            findings[0]
                .source_location
                .as_ref()
                .map(|l| l.file_path.as_str()),
            Some("src/lib.rs")
        );
    }

    #[tokio::test]
    async fn unknown_check_name_is_fail_loud_at_run_not_silent_skip() {
        let (storage, artifact) = seeded_store().await;
        let mut scopes = ScopeRegistry::new();
        scopes.register("primary", Scope::Artifact(artifact.clone()));
        let skill_def = skill_def_with_checks("\"not.registered\"");
        let checks = TableChecks {
            by_name: std::collections::HashMap::new(),
        };
        let seed = NodeIdBuilder::new(&artifact).segment("a").build();

        let err = run_skill_with_checks(
            &storage,
            &scopes,
            &skill_def,
            std::slice::from_ref(&seed),
            None,
            &checks,
        )
        .await
        .unwrap_err();
        assert!(matches!(
            err,
            SkillError::Check(CheckRunError::UnknownCheck { name }) if name == "not.registered"
        ));
    }

    #[tokio::test]
    async fn no_checks_registry_makes_a_named_check_fail_loud() {
        // FORK-B: run_skill (registry-less) over a def naming a check fails loud.
        let (storage, artifact) = seeded_store().await;
        let mut scopes = ScopeRegistry::new();
        scopes.register("primary", Scope::Artifact(artifact.clone()));
        let skill_def = skill_def_with_checks("\"tier2.spawn-without-join\"");
        let seed = NodeIdBuilder::new(&artifact).segment("a").build();

        let err = run_skill(
            &storage,
            &scopes,
            &skill_def,
            std::slice::from_ref(&seed),
            None,
        )
        .await
        .unwrap_err();
        assert!(matches!(
            err,
            SkillError::Check(CheckRunError::UnknownCheck { .. })
        ));
    }

    #[tokio::test]
    async fn findings_over_the_cap_are_truncated_and_reported() {
        let (storage, artifact) = seeded_store().await;
        let mut scopes = ScopeRegistry::new();
        scopes.register("primary", Scope::Artifact(artifact.clone()));
        let skill_def = skill_def_with_checks("\"noisy\"");
        let noisy: Vec<Finding> = (0..MAX_SKILL_FINDINGS + 10)
            .map(|i| located("noisy", &format!("reason {i}")))
            .collect();
        let mut by_name = std::collections::HashMap::new();
        by_name.insert("noisy".to_string(), noisy);
        let checks = TableChecks { by_name };
        let seed = NodeIdBuilder::new(&artifact).segment("a").build();

        let result = run_skill_with_checks(
            &storage,
            &scopes,
            &skill_def,
            std::slice::from_ref(&seed),
            None,
            &checks,
        )
        .await
        .expect("run");
        assert_eq!(result.findings.len(), MAX_SKILL_FINDINGS);
        assert!(
            result
                .unknowns
                .iter()
                .any(|u| u.contains("findings truncated")),
            "cap must be REPORTED, never silent"
        );
    }

    #[tokio::test]
    async fn pinned_run_with_checks_mints_no_read_point_caveat() {
        let (storage, artifact) = seeded_store().await;
        let mut scopes = ScopeRegistry::new();
        scopes.register("primary", Scope::Artifact(artifact.clone()));
        let skill_def = skill_def_with_checks("\"c\"");
        let mut by_name = std::collections::HashMap::new();
        by_name.insert("c".to_string(), Vec::new());
        let checks = TableChecks { by_name };
        let seed = NodeIdBuilder::new(&artifact).segment("a").build();

        let result = run_skill_with_checks(
            &storage,
            &scopes,
            &skill_def,
            std::slice::from_ref(&seed),
            Some(SnapshotPredicate::at(Snapshot::committed(1).unwrap())),
            &checks,
        )
        .await
        .expect("run");
        assert_eq!(
            result.unknowns,
            Vec::<String>::new(),
            "this generic engine cannot know a foreign registry's read point, so a pinned run \
             with checks carries no caveat about one — the registry's crate owns that"
        );
    }

    #[tokio::test]
    async fn an_unknown_check_after_a_capping_one_is_still_fail_loud() {
        // FORK-B hole: even when the FIRST check overflows MAX_SKILL_FINDINGS, a
        // LATER unknown check name is pre-validated up front — the run fails loud
        // with UnknownCheck, never returning an Ok-truncated result that would
        // mask the unknown by never reaching it.
        let (storage, artifact) = seeded_store().await;
        let mut scopes = ScopeRegistry::new();
        scopes.register("primary", Scope::Artifact(artifact.clone()));
        let skill_def = skill_def_with_checks("\"noisy\", \"typo.unknown\"");
        let noisy: Vec<Finding> = (0..MAX_SKILL_FINDINGS + 10)
            .map(|i| located("noisy", &format!("reason {i}")))
            .collect();
        let mut by_name = std::collections::HashMap::new();
        by_name.insert("noisy".to_string(), noisy);
        let checks = TableChecks { by_name };
        let seed = NodeIdBuilder::new(&artifact).segment("a").build();

        let err = run_skill_with_checks(
            &storage,
            &scopes,
            &skill_def,
            std::slice::from_ref(&seed),
            None,
            &checks,
        )
        .await
        .unwrap_err();
        assert!(
            matches!(
                err,
                SkillError::Check(CheckRunError::UnknownCheck { name }) if name == "typo.unknown"
            ),
            "the later unknown check must fail loud, not be masked by the cap"
        );
    }

    /// The WHOLE returned [`SkillResult`], flattened to plain strings so a
    /// characterization red prints the returned ids verbatim rather than a
    /// `NodeId` debug wrapper: nodes, edges as `(from, to, label)`, the
    /// truncation flag, boundary suggestions as `(node, via_edge_kind)`,
    /// unknowns, and the finding COUNT (the lock owns emptiness, not content).
    type SkillRow = (
        Vec<String>,
        Vec<(String, String, String)>,
        bool,
        Vec<(String, String)>,
        Vec<String>,
        usize,
    );

    /// Projects — never asserts. Every expected value is hand-written at the
    /// call site; this only reshapes what the run returned.
    fn skill_row(result: &SkillResult) -> SkillRow {
        (
            result.group.nodes.iter().map(ToString::to_string).collect(),
            result
                .group
                .edges
                .iter()
                .map(|e| (e.from.to_string(), e.to.to_string(), e.label().to_string()))
                .collect(),
            result.group.truncated,
            result
                .suggested_next
                .iter()
                .map(|s| (s.node.to_string(), s.via_edge_kind.clone()))
                .collect(),
            result.unknowns.clone(),
            result.findings.len(),
        )
    }

    /// An `imports` edge between two ids opened at unscaled `Snapshot::new(1)`
    /// (HEAD-readable). Takes ids, not `Node`s, because the dangling arm needs
    /// an endpoint that has no node at all.
    fn chars_edge(artifact: &ArtifactRef, from: &NodeId, to: &NodeId) -> Edge {
        Edge {
            from: from.clone(),
            to: to.clone(),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("imports".into()),
            scope: Scope::Artifact(artifact.clone()),
            algo_provenance: "tree-sitter@0.1.0".into(),
            confidence: 0.9,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            span: None,
            axes: hylla_test_support::fixtures::fixture_axes(),
            version: SnapshotWindow::open(Snapshot::new(1)),
        }
    }

    /// CHARACTERIZATION LOCK on the returned `SkillResult` over one real
    /// in-process SQLite store, at two bounds, before `build_graph_group` moves
    /// off the `GraphSource` port: nodes and edges in returned order, the
    /// `truncated` flag and its unknown, boundary suggestions, and findings
    /// emptiness.
    ///
    /// Every expected value is hand-derived from the fixture, from storage's
    /// `ORDER BY from_id ASC, to_id ASC` edge read and from `run_skill`'s
    /// truncation format string — never from calling the code under test.
    ///
    /// COVERAGE LIMIT: the returned value only, at HEAD (pin `None`). The
    /// dangling endpoint `e` is a NEVER-applied node, not an evicted one; a
    /// historical pin is not exercised; seed `z` reaches the seed-existence
    /// gate but is not claimed as a falsifier here.
    #[tokio::test]
    async fn skill_group_characterization_locks_nodes_edges_truncation_and_suggestions() {
        let storage = SqliteStorage::open_in_memory(hylla_model::GraphRole::Corpus)
            .await
            .expect("open");
        storage.ensure_schema().await.expect("ensure_schema");
        let artifact = ArtifactRef::new("github.com/me/chars", "main").unwrap();
        let scope = Scope::Artifact(artifact.clone());

        let a = make_node(&artifact, "a", 1);
        let b = make_node(&artifact, "b", 1);
        let c = make_node(&artifact, "c", 1);
        let d = make_node(&artifact, "d", 1);
        // Never applied: `e` is the dangling edge endpoint, `z` the absent seed.
        let e_id = NodeIdBuilder::new(&artifact).segment("e").build();
        let z_id = NodeIdBuilder::new(&artifact).segment("z").build();

        let mut cs = make_changeset(
            scope.clone(),
            vec![a.clone(), b.clone(), c.clone(), d.clone()],
        );
        cs.edges = vec![
            chars_edge(&artifact, &a.core.id, &b.core.id),
            chars_edge(&artifact, &a.core.id, &c.core.id),
            chars_edge(&artifact, &b.core.id, &d.core.id),
            // convergent
            chars_edge(&artifact, &c.core.id, &d.core.id),
            // dangling: `e` never exists (apply.rs `close_incident_edges` doc —
            // endpoint existence is read-side-defended, not write-guaranteed)
            chars_edge(&artifact, &c.core.id, &e_id),
            // cycle back to an already-visited node
            chars_edge(&artifact, &d.core.id, &a.core.id),
        ];
        storage.apply(cs).await.expect("apply");

        let mut scopes = ScopeRegistry::new();
        scopes.register("primary", scope);
        let seeds = [a.core.id.clone(), a.core.id.clone(), z_id];

        let bound3 = run_skill(
            &storage,
            &scopes,
            &SkillDef::from_toml(
                "name = \"trace-imports\"\nscope_key = \"primary\"\nedge_kinds = [\"imports\"]\nbound = 3\n",
            )
            .expect("skill def"),
            &seeds,
            None,
        )
        .await
        .expect("run_skill bound 3");

        assert_eq!(
            skill_row(&bound3),
            (
                vec![
                    "github.com/me/chars@main/a".to_string(),
                    "github.com/me/chars@main/b".to_string(),
                    "github.com/me/chars@main/c".to_string(),
                ],
                vec![
                    (
                        "github.com/me/chars@main/a".to_string(),
                        "github.com/me/chars@main/b".to_string(),
                        "imports".to_string(),
                    ),
                    (
                        "github.com/me/chars@main/a".to_string(),
                        "github.com/me/chars@main/c".to_string(),
                        "imports".to_string(),
                    ),
                    (
                        "github.com/me/chars@main/b".to_string(),
                        "github.com/me/chars@main/d".to_string(),
                        "imports".to_string(),
                    ),
                    (
                        "github.com/me/chars@main/c".to_string(),
                        "github.com/me/chars@main/d".to_string(),
                        "imports".to_string(),
                    ),
                ],
                true,
                vec![(
                    "github.com/me/chars@main/d".to_string(),
                    "imports".to_string(),
                )],
                vec![
                    "graph group truncated at bound=3 — more reachable nodes exist beyond this \
                     skill's walk"
                        .to_string()
                ],
                0usize,
            ),
            "bound-3 row"
        );

        let bound4 = run_skill(
            &storage,
            &scopes,
            &SkillDef::from_toml(
                "name = \"trace-imports\"\nscope_key = \"primary\"\nedge_kinds = [\"imports\"]\nbound = 4\n",
            )
            .expect("skill def"),
            &seeds,
            None,
        )
        .await
        .expect("run_skill bound 4");

        assert_eq!(
            skill_row(&bound4),
            (
                vec![
                    "github.com/me/chars@main/a".to_string(),
                    "github.com/me/chars@main/b".to_string(),
                    "github.com/me/chars@main/c".to_string(),
                    "github.com/me/chars@main/d".to_string(),
                ],
                vec![
                    (
                        "github.com/me/chars@main/a".to_string(),
                        "github.com/me/chars@main/b".to_string(),
                        "imports".to_string(),
                    ),
                    (
                        "github.com/me/chars@main/a".to_string(),
                        "github.com/me/chars@main/c".to_string(),
                        "imports".to_string(),
                    ),
                    (
                        "github.com/me/chars@main/b".to_string(),
                        "github.com/me/chars@main/d".to_string(),
                        "imports".to_string(),
                    ),
                    (
                        "github.com/me/chars@main/c".to_string(),
                        "github.com/me/chars@main/d".to_string(),
                        "imports".to_string(),
                    ),
                    (
                        "github.com/me/chars@main/d".to_string(),
                        "github.com/me/chars@main/a".to_string(),
                        "imports".to_string(),
                    ),
                ],
                false,
                Vec::new(),
                Vec::new(),
                0usize,
            ),
            "bound-4 row"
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
