//! Enrichment has a way in: a fresh `settings.db` carries an editable definition
//! `hylla workflow run` can name, so the step that produces every summary in the
//! corpus is reachable without a user first authoring a definition from nothing.
//!
//! The definition is DATA, not compiled behaviour — a user edits or replaces the
//! row and seeding never writes over it (HYLLA.md §1 first rule).

use camino::Utf8PathBuf;
use hylla_settings::{ProfileName, SettingsDb};
use hylla_workflow::{
    CompositeLibrary, Node, WorkflowDefinition, seed_shipped_defaults, shipped_default_definitions,
    validate,
};

/// The id an operator types. Load-bearing as a literal: it is the whole entry point.
const ENRICH_ID: &str = "enrich";

/// The agent kind the enrichment lagom projection is declared for
/// (`packaging/lagom/enrichment.toml`): the step must name THAT kind, or the
/// sealed enrichment ceiling never reaches the spawn.
const ENRICH_AGENT_TYPE: &str = "enrichment";

async fn fresh_db(dir: &tempfile::TempDir) -> SettingsDb {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path");
    SettingsDb::open(&path).await.expect("open settings.db")
}

/// THE ENTRY POINT: after seeding, `enrich` is a listed, loadable, valid
/// definition whose single agent step is routed at the enrichment kind.
#[tokio::test]
async fn a_fresh_install_can_run_enrichment_by_name() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = fresh_db(&dir).await;
    seed_shipped_defaults(&db).await.expect("seed");

    let listed = db.workflow_list(None).await.expect("list");
    assert!(
        listed.items.iter().any(|d| d.id == ENRICH_ID),
        "no enrichment definition ships, so nothing starts enrichment: {:?}",
        listed.items.iter().map(|d| &d.id).collect::<Vec<_>>()
    );

    let def = WorkflowDefinition::load_declared(
        &db,
        ENRICH_ID,
        &CompositeLibrary::shipped().expect("composites"),
    )
    .await
    .expect("load")
    .expect("the enrichment definition is present");
    validate(&def).expect("the shipped enrichment definition validates");

    let agent_types: Vec<&str> = def
        .graph
        .nodes
        .iter()
        .filter_map(|n| match n {
            Node::Agent { agent_type, .. } => Some(agent_type.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        agent_types,
        vec![ENRICH_AGENT_TYPE],
        "the enrichment step must name the kind the sealed enrichment policy is declared for"
    );
}

/// Its prompt RESOLVES through the same registry read a run renders from: a
/// definition whose body no template supplies would fail at spawn, which is a
/// worse entry point than none.
#[tokio::test]
async fn the_enrichment_step_prompt_resolves() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = fresh_db(&dir).await;
    seed_shipped_defaults(&db).await.expect("seed");

    let def = shipped_default_definitions()
        .expect("definitions")
        .into_iter()
        .find(|d| d.id == ENRICH_ID)
        .expect("an enrichment definition ships");

    let mut steps = 0;
    for node in &def.graph.nodes {
        let Node::Agent {
            prompt, for_each, ..
        } = node
        else {
            continue;
        };
        steps += 1;
        // DL-387 item 1: Hylla drains the feed and hands each agent ONE node. The
        // tools are the definition's, never the engine's (DL-311).
        assert_eq!(
            for_each.as_deref(),
            Some(&hylla_workflow::ForEach {
                feed_tool: "hylla_enrichment_ready".into(),
                context_tool: "hylla_enrichment_context".into(),
                bind: "node_id".into(),
                // DL-311 item 3: a node whose agent finished without an accepted
                // submit is tried again, a bounded number of times, then routed
                // as declared.
                retry: Some(hylla_workflow::ItemRetry {
                    max_retries: 2,
                    on_exhausted: hylla_workflow::ItemExhausted::FailStep,
                }),
            })
        );
        let group = ProfileName::parse(&prompt.group).expect("usable group");
        db.group_get(&group).await.expect("group registered");
        let body = db
            .prompt_get(&group, &prompt.node_type, &prompt.action)
            .await
            .expect("the step's prompt resolves")
            .template;

        // The agent's one tool is the write; a body that never names it spawns
        // an agent that submits nothing.
        assert!(
            body.contains("hylla_submit_summary"),
            "the enrichment prompt never names its write: {body}"
        );
        // Naming a tool the agent cannot call sends it looking for one.
        for unreachable in ["hylla_enrichment_ready", "hylla_enrichment_context"] {
            assert!(
                !body.contains(unreachable),
                "the one-node prompt names {unreachable}, which its ceiling drops: {body}"
            );
        }
    }
    assert_eq!(steps, 1, "the enrichment definition is one agent step");
}

/// A user's own row WINS: re-seeding an edited definition never reverts it, so
/// the shipped entry point is a default rather than compiled behaviour.
#[tokio::test]
async fn a_user_edit_of_the_enrichment_definition_survives_reseeding() {
    let dir = tempfile::tempdir().expect("tempdir");
    let db = fresh_db(&dir).await;
    seed_shipped_defaults(&db).await.expect("seed");

    let mut edited = shipped_default_definitions()
        .expect("definitions")
        .into_iter()
        .find(|d| d.id == ENRICH_ID)
        .expect("an enrichment definition ships");
    edited.name = "my own enrichment".to_owned();
    db.workflow_upsert(
        &edited.id,
        &edited.name,
        edited.schema_version,
        &serde_json::to_value(&edited).expect("serialize"),
    )
    .await
    .expect("store the user's edit");

    seed_shipped_defaults(&db).await.expect("re-seed");

    let stored = db.workflow_get(ENRICH_ID).await.expect("get").expect("row");
    assert_eq!(
        stored.name, "my own enrichment",
        "re-seeding reverted a user's edit"
    );
}
