//! Composites are `settings.db` rows, not a compiled list: the shipped `judge` and
//! `fusion` arrive as seeded rows, and what a declaration resolves to is whatever
//! those rows say NOW — inserted, replaced or deleted with no rebuild.

use hylla_settings::SettingsDb;
use hylla_workflow::{
    CompositeError, CompositeLibrary, DEFINITION_SCHEMA_VERSION, Node, WorkflowDefinition,
    WorkflowPersistError, seed_shipped_defaults,
};
use serde_json::{Value, json};

const WF: &str = "wf-review";

/// A declaration with one upstream step and one composite reference named `composite`.
fn declaration(composite: &str) -> Value {
    json!({
        "id": WF,
        "name": "review",
        "schema_version": DEFINITION_SCHEMA_VERSION,
        "graph": {
            "nodes": [
                { "kind": "agent", "id": "draft", "agent_type": "writer",
                  "prompt": { "group": "workflow", "node_type": "writer", "action": "run" },
                  "inputs": {} },
                { "kind": "composite", "id": "review", "composite": composite,
                  "inputs": { "candidates": { "step": "draft", "field": null } } }
            ],
            "edges": [ { "from": "draft", "to": "review" } ]
        }
    })
}

/// A one-agent composite body reading the `candidates` parameter.
fn composite_row(name: &str, agent_type: &str) -> Value {
    json!({
        "name": name,
        "schema_version": DEFINITION_SCHEMA_VERSION,
        "body": {
            "nodes": [ { "kind": "agent", "id": "score", "agent_type": agent_type,
                         "prompt": { "group": "workflow", "node_type": agent_type, "action": "score" },
                         "inputs": { "candidates": { "step": "candidates", "field": null } } } ],
            "edges": []
        }
    })
}

async fn seeded() -> SettingsDb {
    let db = SettingsDb::open_in_memory().await.expect("settings db");
    seed_shipped_defaults(&db).await.expect("seed");
    db
}

/// Stores the declaration naming `composite`, then resolves it through the ONE
/// call every host reads with — which builds the library from `settings.db` at
/// call time.
async fn resolve(
    db: &SettingsDb,
    composite: &str,
) -> Result<WorkflowDefinition, WorkflowPersistError> {
    db.workflow_upsert(
        WF,
        "review",
        DEFINITION_SCHEMA_VERSION,
        &declaration(composite),
    )
    .await
    .expect("store declaration");
    Ok(WorkflowDefinition::load_stored(db, WF)
        .await?
        .expect("declaration present"))
}

/// The agent types the lowered `review` scope runs, in body order.
fn review_agent_types(def: &WorkflowDefinition) -> Vec<String> {
    let scope = def
        .graph
        .nodes
        .iter()
        .find(|n| n.id() == "review")
        .expect("review scope");
    let Node::Parallel { body, .. } = scope else {
        panic!("a composite reference lowers to a parallel scope, got {scope:?}");
    };
    body.nodes
        .iter()
        .map(|n| match n {
            Node::Agent { agent_type, .. } => agent_type.clone(),
            other => panic!("unexpected node {other:?}"),
        })
        .collect()
}

#[tokio::test]
async fn shipped_composites_arrive_as_seeded_rows() {
    let db = SettingsDb::open_in_memory().await.expect("settings db");
    let report = seed_shipped_defaults(&db).await.expect("seed");
    assert_eq!(report.composites_inserted, 3, "{report:?}");

    let shipped = CompositeLibrary::shipped().expect("shipped");
    for def in shipped.defs() {
        let row = db
            .composite_get(&def.name)
            .await
            .expect("get")
            .unwrap_or_else(|| panic!("{} was not seeded", def.name));
        assert_eq!(row.body, serde_json::to_value(def).expect("json"));
    }
    let stored = CompositeLibrary::from_settings(&db).await.expect("load");
    assert_eq!(stored.declared(), vec!["bage-fusion", "fusion", "judge"]);

    let again = seed_shipped_defaults(&db).await.expect("re-seed");
    assert_eq!(
        again.composites_inserted, 0,
        "re-seeding must insert nothing"
    );
}

#[tokio::test]
async fn replacing_the_seeded_row_changes_what_runs() {
    let db = seeded().await;
    let before = resolve(&db, "judge").await.expect("shipped judge resolves");
    assert_eq!(review_agent_types(&before), vec!["judge"]);

    db.composite_upsert("judge", &composite_row("judge", "strict-judge"))
        .await
        .expect("replace judge");
    let after = resolve(&db, "judge")
        .await
        .expect("replaced judge resolves");
    assert_eq!(review_agent_types(&after), vec!["strict-judge"]);

    // A re-seed must not revert the user's replacement, and says so.
    let report = seed_shipped_defaults(&db).await.expect("re-seed");
    assert_eq!(report.composites_newer_shipped, vec!["judge".to_string()]);
    assert!(report.composites_updated.is_empty(), "{report:?}");
    let reseeded = resolve(&db, "judge").await.expect("resolves");
    assert_eq!(review_agent_types(&reseeded), vec!["strict-judge"]);
}

#[tokio::test]
async fn deleting_the_seeded_row_refuses_rather_than_falling_back() {
    let db = seeded().await;
    resolve(&db, "judge")
        .await
        .expect("accept control: judge resolves while stored");

    assert!(db.composite_delete("judge").await.expect("delete"));
    let err = resolve(&db, "judge")
        .await
        .expect_err("a deleted composite must refuse");
    let WorkflowPersistError::Composite(CompositeError::UnknownComposite {
        composite,
        declared,
        ..
    }) = err
    else {
        panic!("expected UnknownComposite, got {err:?}");
    };
    assert_eq!(composite, "judge");
    assert_eq!(
        declared,
        vec!["bage-fusion".to_string(), "fusion".to_string()]
    );
}

/// A DELETION SURVIVES THE NEXT RUN. Every host seeds on the way in, so an
/// insert-if-absent seed resurrects a deleted composite and silently overrides
/// the user's removal; `shipped_seed_rows` records the name once, so it does not.
///
/// The POSITIVE CONTROL is in the same test: `triage`, a name never seeded, is
/// still inserted by the same pass, so a seed that had simply stopped writing
/// anything cannot pass.
#[tokio::test]
async fn a_deleted_composite_is_not_resurrected_by_the_next_seed() {
    let db = seeded().await;
    assert!(db.composite_delete("judge").await.expect("delete"));

    db.composite_upsert("triage", &composite_row("triage", "triager"))
        .await
        .expect("store the control");
    db.composite_delete("triage")
        .await
        .expect("remove it again");

    let report = seed_shipped_defaults(&db).await.expect("re-seed");
    assert_eq!(
        report.composites_inserted, 0,
        "a seeded name must never be written twice: {report:?}"
    );
    assert!(
        db.composite_get("judge").await.expect("get").is_none(),
        "the next run resurrected a composite the user deleted"
    );
    let err = resolve(&db, "judge")
        .await
        .expect_err("a deleted composite must refuse after re-seeding too");
    assert!(
        matches!(
            err,
            WorkflowPersistError::Composite(CompositeError::UnknownComposite { .. })
        ),
        "{err:?}"
    );

    // Control: a name `shipped_seed_rows` never recorded still lands.
    assert_eq!(
        db.composite_seed_shipped(&[("triage".to_string(), composite_row("triage", "triager"))])
            .await
            .expect("seed a name never recorded")
            .inserted,
        1
    );
}

/// The shipped composites at the PREVIOUS format version, as an older build
/// would have seeded them.
fn stale_shipped_rows() -> Vec<(String, Value)> {
    CompositeLibrary::shipped()
        .expect("shipped")
        .defs()
        .map(|def| {
            let mut body = serde_json::to_value(def).expect("json");
            body["schema_version"] = json!(DEFINITION_SCHEMA_VERSION - 1);
            (def.name.clone(), body)
        })
        .collect()
}

/// A FORMAT BUMP DOES NOT STRAND UNEDITED ROWS. Rows an older build seeded at
/// the previous version are unusable here; the next seed replaces them because
/// nobody edited them, and the workflow resolves again.
#[tokio::test]
async fn a_format_bump_repairs_the_unedited_seeded_rows() {
    let db = SettingsDb::open_in_memory().await.expect("settings db");
    db.composite_seed_shipped(&stale_shipped_rows())
        .await
        .expect("the older build's seed");
    let err = resolve(&db, "judge")
        .await
        .expect_err("control: a stale row is unusable before the repair");
    assert!(
        matches!(&err, WorkflowPersistError::Composite(CompositeError::StoredRow { source, .. })
            if matches!(**source, CompositeError::SchemaVersionMismatch { .. })),
        "{err:?}"
    );

    let report = seed_shipped_defaults(&db).await.expect("this build's seed");
    assert_eq!(
        report.composites_updated,
        vec![
            "bage-fusion".to_string(),
            "fusion".to_string(),
            "judge".to_string()
        ],
        "{report:?}"
    );
    assert!(report.composites_newer_shipped.is_empty(), "{report:?}");
    let def = resolve(&db, "judge")
        .await
        .expect("the repaired row resolves");
    assert_eq!(review_agent_types(&def), vec!["judge"]);
}

/// A BAD ROW FAILS ONLY THE WORKFLOWS THAT NAME IT. The reviewer's row — a
/// node `kind` of `null` inside `judge` — refuses a declaration referencing
/// `judge`, naming the row and the pointer; a declaration referencing another
/// composite, a shipped workflow using none, and a missing id are untouched.
#[tokio::test]
async fn a_bad_row_fails_only_the_workflows_that_reference_it() {
    let db = seeded().await;
    let mut broken = composite_row("judge", "judge");
    broken["body"]["nodes"][0]["kind"] = Value::Null;
    db.composite_upsert("judge", &broken)
        .await
        .expect("break judge");
    db.composite_upsert("triage", &composite_row("triage", "triager"))
        .await
        .expect("store triage");

    let err = resolve(&db, "judge")
        .await
        .expect_err("a declaration naming the bad row must refuse");
    let WorkflowPersistError::Composite(CompositeError::StoredRow { name, path, .. }) = &err else {
        panic!("expected StoredRow, got {err:?}");
    };
    assert_eq!(name, "judge");
    assert_eq!(path, "/body/nodes/0/kind");
    let rendered = err.to_string();
    assert!(
        rendered.contains("\"judge\"") && rendered.contains("/body/nodes/0/kind"),
        "{rendered}"
    );

    let def = resolve(&db, "triage")
        .await
        .expect("a declaration naming another composite still resolves");
    assert_eq!(review_agent_types(&def), vec!["triager"]);

    let shipped = WorkflowDefinition::load_stored(&db, "plan-build-review")
        .await
        .expect("a workflow using no composite ignores the bad row");
    assert!(shipped.is_some(), "the shipped workflow must still load");

    let missing = WorkflowDefinition::load_stored(&db, "no-such-wf")
        .await
        .expect("a missing id is not a composite error");
    assert!(missing.is_none());
}

/// An unknown-composite refusal still names every stored composite, including
/// the rows the lazy read never decoded.
#[tokio::test]
async fn an_unknown_composite_names_every_stored_row() {
    let db = seeded().await;
    db.composite_upsert("broken", &json!({ "not": "a composite" }))
        .await
        .expect("store");
    let err = resolve(&db, "absent")
        .await
        .expect_err("an absent composite refuses");
    let WorkflowPersistError::Composite(CompositeError::UnknownComposite { declared, .. }) = err
    else {
        panic!("expected UnknownComposite, got {err:?}");
    };
    assert_eq!(declared, vec!["bage-fusion", "broken", "fusion", "judge"]);
}

#[tokio::test]
async fn a_composite_nobody_compiled_resolves_from_its_row() {
    let db = seeded().await;
    resolve(&db, "triage")
        .await
        .expect_err("control: absent before the row exists");

    db.composite_upsert("triage", &composite_row("triage", "triager"))
        .await
        .expect("store");
    let def = resolve(&db, "triage")
        .await
        .expect("stored composite resolves");
    assert_eq!(review_agent_types(&def), vec!["triager"]);
}

/// A stored composite may name a hook kind. Refusing an UNDECLARED one is the
/// engine's door (`check_arm_hook_kinds`), and that door can only fire if the
/// name SURVIVES lowering — so this asserts the surviving name, which is the link
/// between the editable row and the refusal.
///
/// The referencing WORKFLOW owns `hook_kinds`, not the composite: a stored
/// composite using a user's own kind needs that kind declared by every
/// declaration that references it.
#[tokio::test]
async fn a_stored_composites_hook_kind_survives_lowering() {
    let db = seeded().await;
    db.composite_upsert(
        "gated",
        &json!({
            "name": "gated",
            "schema_version": DEFINITION_SCHEMA_VERSION,
            "body": {
                "nodes": [ { "kind": "conditional", "id": "pick", "inputs": {}, "arms": [
                    { "predicate": "true", "hook_kind": "never-declared-kind",
                      "body": { "nodes": [], "edges": [] } },
                    { "body": { "nodes": [], "edges": [] } }
                ] } ],
                "edges": []
            }
        }),
    )
    .await
    .expect("store");

    let def = resolve(&db, "gated").await.expect("the row resolves");
    let rendered = serde_json::to_string(&def).expect("json");
    assert!(
        rendered.contains("never-declared-kind"),
        "the hook kind was dropped by lowering, so no run door can refuse it: {rendered}"
    );
}

#[tokio::test]
async fn a_bad_row_refuses_the_library_naming_the_row() {
    let db = seeded().await;
    db.composite_upsert("broken", &json!({ "not": "a composite" }))
        .await
        .expect("store");
    let err = CompositeLibrary::from_settings(&db)
        .await
        .expect_err("malformed row must refuse");
    let CompositeError::StoredRow { name, path, source } = err else {
        panic!("expected StoredRow, got {err:?}");
    };
    assert_eq!(name, "broken");
    assert_eq!(path, "/not", "the unknown field is the location");
    assert!(matches!(*source, CompositeError::Json(_)), "{source:?}");

    db.composite_delete("broken").await.expect("delete");
    db.composite_upsert("alias", &composite_row("judge", "judge"))
        .await
        .expect("store");
    let err = CompositeLibrary::from_settings(&db)
        .await
        .expect_err("a row filed under another name must refuse");
    let CompositeError::StoredRow { name, path, source } = err else {
        panic!("expected StoredRow, got {err:?}");
    };
    assert_eq!(name, "alias");
    assert_eq!(path, "/name");
    assert!(
        matches!(&*source, CompositeError::NameMismatch { row, declared } if row == "alias" && declared == "judge"),
        "{source:?}"
    );

    db.composite_delete("alias").await.expect("delete");
    // A body that references a composite — itself included — is refused by the
    // `Graph` decode: `kind` is the five primitives' tag under
    // `deny_unknown_fields`, so a stored self-reference cannot become a cycle to
    // bound. The row is the ONE a user can edit, so the refusal is observed here
    // rather than argued from the type.
    db.composite_upsert(
        "ouroboros",
        &json!({
            "name": "ouroboros",
            "schema_version": DEFINITION_SCHEMA_VERSION,
            "body": {
                "nodes": [ { "kind": "composite", "id": "again", "composite": "ouroboros",
                             "inputs": {} } ],
                "edges": []
            }
        }),
    )
    .await
    .expect("store");
    let err = CompositeLibrary::from_settings(&db)
        .await
        .expect_err("a self-referencing row must refuse");
    assert!(
        matches!(&err, CompositeError::StoredRow { name, path, source }
            if name == "ouroboros" && path == "/body/nodes/0/kind"
                && matches!(**source, CompositeError::Json(_))),
        "{err:?}"
    );

    db.composite_delete("ouroboros").await.expect("delete");
    let mut stale = composite_row("stale", "x");
    stale["schema_version"] = json!(DEFINITION_SCHEMA_VERSION - 1);
    db.composite_upsert("stale", &stale).await.expect("store");
    let err = CompositeLibrary::from_settings(&db)
        .await
        .expect_err("a stale-format row must refuse");
    assert!(
        matches!(&err, CompositeError::StoredRow { name, path, source }
            if name == "stale" && path == "/schema_version"
                && matches!(**source, CompositeError::SchemaVersionMismatch { .. })),
        "{err:?}"
    );
}

/// The pointer the refusal of one stored composite body names.
async fn stored_row_path(body: Value) -> String {
    let db = SettingsDb::open_in_memory().await.expect("settings db");
    db.composite_upsert("probe", &body).await.expect("store");
    match CompositeLibrary::from_settings(&db).await {
        Err(CompositeError::StoredRow { path, .. }) => path,
        other => panic!("expected StoredRow, got {other:?}"),
    }
}

/// The locator narrows into a conditional's arm body, stops at a bare-string
/// node rather than inventing a `/kind` key it does not have, and escapes `~`
/// and `/` per RFC 6901.
#[tokio::test]
async fn the_locator_names_arm_bodies_bare_nodes_and_escaped_keys() {
    let mut arm = composite_row("probe", "x");
    arm["body"]["nodes"] = json!([ { "kind": "conditional", "id": "pick", "inputs": {}, "arms": [
        { "predicate": "true", "body": { "nodes": [], "edges": [] } },
        { "body": { "nodes": [ { "kind": null, "id": "bad" } ], "edges": [] } }
    ] } ]);
    assert_eq!(
        stored_row_path(arm).await,
        "/body/nodes/0/arms/1/body/nodes/0/kind"
    );

    let mut bare = composite_row("probe", "x");
    bare["body"]["nodes"] = json!(["not a node"]);
    assert_eq!(stored_row_path(bare).await, "/body/nodes/0");

    let mut escaped = composite_row("probe", "x");
    escaped["a/b~c"] = json!(1);
    assert_eq!(stored_row_path(escaped).await, "/a~1b~0c");
}

/// A composite referenced deep inside parallel, pipeline and loop bodies is
/// still loaded: the lazy read must find references at any depth.
#[tokio::test]
async fn a_composite_referenced_inside_nested_bodies_resolves() {
    let db = seeded().await;
    let mut nodes = Vec::new();
    for kind in ["parallel", "pipeline", "loop"] {
        let name = format!("plain-{kind}");
        db.composite_upsert(
            &name,
            &json!({
                "name": name,
                "schema_version": DEFINITION_SCHEMA_VERSION,
                "body": { "nodes": [ { "kind": "agent", "id": format!("solo-{kind}"),
                    "agent_type": format!("soloist-{kind}"),
                    "prompt": { "group": "workflow", "node_type": "soloist", "action": "run" },
                    "inputs": {} } ], "edges": [] }
            }),
        )
        .await
        .expect("store");
        let reference =
            json!({ "kind": "composite", "id": format!("ref-{kind}"), "composite": name });
        let mut scope = json!({ "kind": kind, "id": format!("in-{kind}"),
            "body": { "nodes": [reference], "edges": [] } });
        if kind == "loop" {
            scope["max_iterations"] = json!(1);
        }
        nodes.push(scope);
    }
    db.workflow_upsert(
        "wf-nested",
        "nested",
        DEFINITION_SCHEMA_VERSION,
        &json!({
            "id": "wf-nested", "name": "nested", "schema_version": DEFINITION_SCHEMA_VERSION,
            "graph": { "nodes": nodes, "edges": [] }
        }),
    )
    .await
    .expect("store declaration");

    let def = WorkflowDefinition::load_stored(&db, "wf-nested")
        .await
        .expect("every nested reference resolves")
        .expect("present");
    let rendered = serde_json::to_string(&def).expect("json");
    for kind in ["parallel", "pipeline", "loop"] {
        assert!(
            rendered.contains(&format!("\"soloist-{kind}\"")),
            "{kind}: {rendered}"
        );
    }
}

/// A workflow row that does not decode, and uses no composite, is refused as
/// a CORRUPT WORKFLOW ROW naming the row and the pointer — never as a
/// composite error.
#[tokio::test]
async fn a_corrupt_workflow_row_is_named_as_the_row() {
    let db = seeded().await;
    db.workflow_upsert(
        "wf-corrupt",
        "corrupt",
        DEFINITION_SCHEMA_VERSION,
        &json!({
            "id": "wf-corrupt", "name": "corrupt", "schema_version": DEFINITION_SCHEMA_VERSION,
            "graph": { "nodes": [ { "kind": null, "id": "a" } ], "edges": [] }
        }),
    )
    .await
    .expect("raw write");

    let err = WorkflowDefinition::load_stored(&db, "wf-corrupt")
        .await
        .expect_err("a corrupt row must refuse");
    let WorkflowPersistError::CorruptDefinition { id, path, .. } = &err else {
        panic!("expected CorruptDefinition, got {err:?}");
    };
    assert_eq!(id, "wf-corrupt");
    assert_eq!(path, "/graph/nodes/0/kind");
    let text = err.to_string();
    assert!(
        text.contains("\"wf-corrupt\"") && text.contains("/graph/nodes/0/kind"),
        "{text}"
    );
}

/// A KEPT EDIT THAT IS NOW UNUSABLE says what is wrong and what the user can
/// do today, in plain words; the decoder's text stays one level down.
#[tokio::test]
async fn an_unusable_kept_edit_says_what_to_do() {
    let db = SettingsDb::open_in_memory().await.expect("settings db");
    db.composite_seed_shipped(&stale_shipped_rows())
        .await
        .expect("the older build's seed");
    let mut edited = stale_shipped_rows()
        .into_iter()
        .find(|(n, _)| n == "judge")
        .expect("judge")
        .1;
    edited["body"]["nodes"][0]["agent_type"] = json!("my-judge");
    db.composite_upsert("judge", &edited)
        .await
        .expect("user edit");

    let report = seed_shipped_defaults(&db).await.expect("this build's seed");
    assert_eq!(report.composites_newer_shipped, vec!["judge".to_string()]);

    let err = resolve(&db, "judge")
        .await
        .expect_err("the kept edit is still at the old format");
    let old = DEFINITION_SCHEMA_VERSION - 1;
    let new = DEFINITION_SCHEMA_VERSION;
    assert_eq!(
        err.to_string(),
        format!(
            "Composite \"judge\" is from an older format (v{old}; this build reads v{new}). \
             Update it to v{new} by hand in settings.db, table workflow_composites."
        )
    );

    // Broken JSON: the headline names the row and place; serde stays in source.
    let mut broken = composite_row("judge", "judge");
    broken["body"]["nodes"][0]["kind"] = Value::Null;
    db.composite_upsert("judge", &broken).await.expect("break");
    let err = resolve(&db, "judge").await.expect_err("broken");
    let headline = err.to_string();
    assert_eq!(
        headline,
        "Composite \"judge\" is broken at /body/nodes/0/kind. Fix it in settings.db, table \
         workflow_composites."
    );
    let source = std::error::Error::source(&err).expect("the decoder's detail is kept");
    assert!(source.to_string().contains("invalid type"), "{source}");
}

/// An edited composite is reviewed with both sides alongside the settings-owned sets, and a
/// reset puts the shipped body back so the next seed reads it as unedited.
#[tokio::test]
async fn an_edited_composite_is_reviewed_and_reset_to_the_shipped_body() {
    let db = seeded().await;
    hylla_workflow::seed_shipped_defaults(&db)
        .await
        .expect("re-seed");
    assert!(
        hylla_workflow::shipped_differences(&db)
            .await
            .expect("review")
            .is_empty()
    );

    db.composite_upsert("judge", &composite_row("judge", "strict-judge"))
        .await
        .expect("edit");
    let review = hylla_workflow::shipped_differences(&db)
        .await
        .expect("review");
    let [diff] = review.as_slice() else {
        panic!("one difference: {review:?}");
    };
    assert_eq!(diff.id, "workflow_composites/judge");
    assert_eq!(diff.yours, composite_row("judge", "strict-judge"));

    hylla_workflow::reset_to_shipped(&db, "workflow_composites/judge")
        .await
        .expect("reset");
    assert_eq!(
        review_agent_types(&resolve(&db, "judge").await.expect("resolves")),
        ["judge"]
    );
    let again = seed_shipped_defaults(&db).await.expect("re-seed");
    assert!(again.composites_newer_shipped.is_empty(), "{again:?}");

    let err = hylla_workflow::reset_to_shipped(&db, "workflow_composites/mine")
        .await
        .expect_err("nothing shipped under that name");
    assert!(
        matches!(
            &err,
            hylla_workflow::ResetError::Settings(hylla_settings::SettingsError::NotShipped { id })
                if id == "workflow_composites/mine"
        ),
        "{err:?}"
    );
    // One sentence, said once: no wrapper, no source repeating it.
    assert_eq!(
        err.to_string(),
        "`workflow_composites/mine` has no shipped default to reset to; \
         `hylla settings review` lists settings you can reset"
    );
    assert!(std::error::Error::source(&err).is_none(), "{err:?}");
}
