//! Hylla's own process ships as editable rows in a fresh `settings.db`, never
//! as compiled behaviour: the default definition lists, loads and validates,
//! every prompt key it and the shipped composites reference resolves through the
//! same registry reads a run renders from, and re-seeding never reverts an edit.

use std::collections::BTreeSet;

use camino::Utf8PathBuf;
use hylla_settings::{ProfileName, SettingsDb};
use hylla_workflow::{
    CompositeLibrary, GateExpiry, Graph, Node, PromptKey, WorkflowDefinition,
    seed_shipped_defaults, shipped_default_definitions, validate,
};

const DEFAULT_ID: &str = "plan-build-review";

/// The enrichment entry point. Sorts before [`DEFAULT_ID`].
const ENRICH_ID: &str = "enrich";

/// The concept entry point. Sorts before [`ENRICH_ID`].
const CONCEPTS_ID: &str = "concepts";

/// A settings file in its own tempdir: nothing here resolves the platform data
/// dir, so no test can reach real state.
async fn fresh_db(dir: &tempfile::TempDir) -> SettingsDb {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
    SettingsDb::open(&path)
        .await
        .expect("open fresh settings.db")
}

fn agent_keys(graph: &Graph, out: &mut BTreeSet<PromptKey>) {
    for node in &graph.nodes {
        match node {
            Node::Agent { prompt: key, .. } | Node::AgentOfType { task: key, .. } => {
                out.insert(key.clone());
            }
            Node::Parallel { body, .. } | Node::Pipeline { body, .. } | Node::Loop { body, .. } => {
                agent_keys(body, out)
            }
            Node::Conditional { arms, .. } => {
                for arm in arms {
                    agent_keys(&arm.body, out);
                }
            }
        }
    }
}

/// Resolves `key` exactly as a run's prompt render does: the group must be
/// registered, then the full key must hold a body.
async fn resolves(db: &SettingsDb, key: &PromptKey) -> Result<String, String> {
    let group = ProfileName::parse(&key.group).map_err(|e| format!("{key:?}: {e}"))?;
    db.group_get(&group)
        .await
        .map_err(|e| format!("{key:?}: {e}"))?;
    db.prompt_get(&group, &key.node_type, &key.action)
        .await
        .map(|row| row.template)
        .map_err(|e| format!("{key:?}: {e}"))
}

#[tokio::test]
async fn fresh_settings_db_ships_the_default_process_as_editable_definitions() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = fresh_db(&dir).await;
    assert!(
        db.workflow_list(None).await.expect("list").items.is_empty(),
        "a fresh file starts with no definitions"
    );

    let report = seed_shipped_defaults(&db).await.expect("seed");
    assert_eq!(report.definitions_inserted, 3);
    assert!(report.prompts_inserted >= 9, "{report:?}");

    // Listed. Exact, so a definition added without a test stating its entry
    // point fails here rather than shipping unannounced.
    let listed = db.workflow_list(None).await.expect("list");
    assert!(!listed.truncated);
    let mut ids: Vec<&str> = listed.items.iter().map(|d| d.id.as_str()).collect();
    ids.sort_unstable();
    assert_eq!(ids, vec![CONCEPTS_ID, ENRICH_ID, DEFAULT_ID]);

    // Returned by the settings read and validated by the typed load gate.
    let def = WorkflowDefinition::load_declared(
        &db,
        DEFAULT_ID,
        &CompositeLibrary::shipped().expect("lib"),
    )
    .await
    .expect("load")
    .expect("present");
    validate(&def).expect("the default validates");

    // Shape: plan → review → build → review → human commit, each review able
    // to send work back, the commit gated on the developer with a declared
    // timeout that fails the run.
    let ids: Vec<&str> = def.graph.nodes.iter().map(Node::id).collect();
    assert_eq!(
        ids,
        vec![
            "plan",
            "plan_review",
            "plan_rework",
            "build",
            "build_review",
            "build_rework",
            "commit"
        ]
    );
    for rework in ["plan_rework", "build_rework"] {
        let node = def
            .graph
            .nodes
            .iter()
            .find(|n| n.id() == rework)
            .expect("rework");
        let Node::Conditional { arms, .. } = node else {
            panic!("{rework} must be a conditional");
        };
        assert!(
            arms[0].predicate.is_some() && !arms[0].body.nodes.is_empty(),
            "{rework}: the first arm sends the work back"
        );
    }
    let gate = def
        .graph
        .nodes
        .iter()
        .find(|n| n.id() == "commit")
        .and_then(Node::gate)
        .expect("commit is gated");
    assert_eq!(gate.recipient.as_deref(), Some("developer"));
    assert!(gate.timeout_ms.is_some_and(|t| t > 0));
    assert_eq!(gate.on_expiry, Some(GateExpiry::Fail));

    // Every prompt key the default and each shipped composite reference resolves.
    let mut keys = BTreeSet::new();
    agent_keys(&def.graph, &mut keys);
    let lib = CompositeLibrary::shipped().expect("lib");
    for name in ["judge", "fusion", "bage-fusion"] {
        agent_keys(&lib.get(name).expect("shipped composite").body, &mut keys);
    }
    assert!(keys.contains(&PromptKey::new("workflow", "judge", "score")));
    assert!(keys.contains(&PromptKey::new("workflow", "fusion", "compose")));
    for key in &keys {
        let body = resolves(&db, key)
            .await
            .unwrap_or_else(|e| panic!("unresolved: {e}"));
        assert!(!body.trim().is_empty(), "{key:?}: empty body");
    }

    // The audit brief is DELIVERABLE, not merely present: the key `spawn_audit`
    // carries resolves out of the seeded registry to a real body.
    let audit_key = PromptKey::new("workflow", "audit", "report");
    let audit = resolves(&db, &audit_key)
        .await
        .unwrap_or_else(|e| panic!("the audit brief must resolve from the registry: {e}"));
    assert!(audit.contains("root_cause"), "{audit}");
    assert!(audit.contains("HYLLA_DATA"), "{audit}");

    // REPLACING the row changes what a spawn sends. The whole point of shipping
    // the brief as a definition is that a user rewrites it without a recompile,
    // and only a read-after-write through the SAME registry a run renders from
    // can show that — a compiled string would be unmoved here.
    let group = ProfileName::parse(&audit_key.group).expect("the shipped group is a valid name");
    db.prompt_upsert(
        &[],
        &group,
        &audit_key.node_type,
        &audit_key.action,
        "classify into the declared_modes only and reply with the evidence you used",
    )
    .await
    .expect("a shipped prompt row is editable");
    let replaced = resolves(&db, &audit_key)
        .await
        .expect("the replacement resolves");
    assert_ne!(replaced, audit, "the edit must reach the render path");
    assert!(
        !replaced.contains("root_cause"),
        "the shipped body must be gone, not merged: {replaced}"
    );

    // Every shipped definition is one that was seeded, by id.
    let shipped = shipped_default_definitions().expect("shipped");
    let mut shipped_ids: Vec<&str> = shipped.iter().map(|d| d.id.as_str()).collect();
    shipped_ids.sort_unstable();
    assert_eq!(shipped_ids, vec![CONCEPTS_ID, ENRICH_ID, DEFAULT_ID]);
}

/// The concept process: one extract agent per container, THEN one judge per
/// queued pair — each a declared fan-out over its own feed, context and route,
/// so the engine carries no concept vocabulary.
#[tokio::test]
async fn the_concept_process_extracts_per_container_then_judges_per_pair() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = fresh_db(&dir).await;
    seed_shipped_defaults(&db).await.expect("seed");
    let def = WorkflowDefinition::load_declared(
        &db,
        CONCEPTS_ID,
        &CompositeLibrary::shipped().expect("lib"),
    )
    .await
    .expect("load")
    .expect("present");
    validate(&def).expect("the concept process validates");

    let steps: Vec<(&str, &str, &str, &str)> = def
        .graph
        .nodes
        .iter()
        .map(|n| match n {
            Node::Agent {
                id,
                agent_type,
                for_each: Some(fe),
                ..
            } => (
                id.as_str(),
                agent_type.as_str(),
                fe.feed_tool.as_str(),
                fe.context_tool.as_str(),
            ),
            other => panic!("not a fan-out step: {other:?}"),
        })
        .collect();
    assert_eq!(
        steps,
        vec![
            (
                "extract",
                "concept-extract",
                "hylla_concept_extract_feed",
                "hylla_concept_extract_context"
            ),
            (
                "judge",
                "concept-judge",
                "hylla_concept_verdict_ready",
                "hylla_concept_verdict_context"
            ),
        ]
    );
    assert!(
        def.graph
            .edges
            .iter()
            .any(|e| e.from == "extract" && e.to == "judge"),
        "the judge runs after extraction queued its pairs"
    );
    for action in ["extract", "judge"] {
        let key = PromptKey::new("workflow", "concept", action);
        let body = resolves(&db, &key).await.expect("the step prompt resolves");
        assert!(
            !body.contains("⟦HYLLA_CONTENT⟧"),
            "{action}: a delivered body carries no slot"
        );
    }
}

#[tokio::test]
async fn reseeding_keeps_a_users_edits() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = fresh_db(&dir).await;
    seed_shipped_defaults(&db).await.expect("seed");

    let mut def = WorkflowDefinition::load(&db, DEFAULT_ID)
        .await
        .expect("load")
        .expect("present");
    def.name = "my own process".into();
    def.persist(&db).await.expect("edit definition");
    let group = ProfileName::parse("workflow").expect("group");
    db.prompt_upsert(&[], &group, "plan", "draft", "my own plan prompt")
        .await
        .expect("edit prompt");

    let again = seed_shipped_defaults(&db).await.expect("re-seed");
    assert_eq!(again.definitions_inserted, 0);
    assert_eq!(again.prompts_inserted, 0);

    let kept = WorkflowDefinition::load(&db, DEFAULT_ID)
        .await
        .expect("load")
        .expect("present");
    assert_eq!(kept.name, "my own process");
    assert_eq!(
        db.prompt_get(&group, "plan", "draft")
            .await
            .expect("get")
            .template,
        "my own plan prompt"
    );
}

/// Shipped prompt rows seed ONCE PER NAME: a deleted body stays deleted on
/// every later open. Before this, an insert-if-absent seed resurrected it. The
/// shipped profile lands naming its described component.
#[tokio::test]
async fn a_deleted_shipped_prompt_stays_deleted() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = fresh_db(&dir).await;
    let first = seed_shipped_defaults(&db).await.expect("seed");
    assert!(first.components_inserted >= 2, "{first:?}");
    assert_eq!(first.profiles_inserted, 1, "{first:?}");

    let group = ProfileName::parse("workflow").expect("group");
    assert!(
        db.prompt_delete(&group, "plan", "draft")
            .await
            .expect("delete a shipped body")
    );
    let again = seed_shipped_defaults(&db).await.expect("re-seed");
    assert_eq!(again.prompts_inserted, 0, "{again:?}");
    assert!(
        db.prompt_get(&group, "plan", "draft").await.is_err(),
        "a deleted shipped body came back"
    );

    let default = ProfileName::parse("default").expect("name");
    let profile = db.profile_get(&default).await.expect("shipped profile");
    assert_eq!(profile.components, vec![default.clone()]);
    for component in ["default", "workflow"] {
        let row = db
            .group_get(&ProfileName::parse(component).expect("name"))
            .await
            .expect("shipped component");
        assert!(row.description.is_some(), "{component} ships undescribed");
    }
}

#[tokio::test]
async fn a_deleted_default_is_reseeded_but_nothing_else_moves() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = fresh_db(&dir).await;
    seed_shipped_defaults(&db).await.expect("seed");
    assert!(db.workflow_delete(DEFAULT_ID).await.expect("delete"));
    let again = seed_shipped_defaults(&db).await.expect("re-seed");
    assert_eq!(again.definitions_inserted, 1);
    assert_eq!(again.prompts_inserted, 0);
}
