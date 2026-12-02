use hylla_workflow::WorkflowDefinition;
use serde_json::{Value, json};

#[test]
fn typed_step_pins_project_space_and_start_folder() {
    let legacy = json!({
        "id": "build", "name": "Build", "schema_version": 3,
        "graph": {"nodes": [{
            "kind": "agent_of_type", "id": "worker", "agent_type": "builder",
            "task": {"group": "g", "node_type": "builder", "action": "build"}
        }]}
    });
    let decode = |wire: &Value| {
        serde_json::from_value::<WorkflowDefinition>(wire.clone()).expect("version 3 definition")
    };
    // A legacy step has no resolved project. Reading it is not permission to launch it.
    let encoded = serde_json::to_value(decode(&legacy)).expect("encode legacy definition");
    let step = &encoded["graph"]["nodes"][0];
    for field in ["project", "space", "start_folder"] {
        assert!(step.get(field).is_none(), "legacy step acquired {field}");
    }
    let mut malformed = legacy.clone();
    malformed["graph"]["nodes"][0]["project"] = json!("alpha");
    malformed["graph"]["nodes"][0]["space"] = Value::Null;
    assert!(
        serde_json::from_value::<WorkflowDefinition>(malformed).is_err(),
        "an explicit null space must not select the project's default"
    );
    let pinned = |project: &str, space: Option<&str>, folder: &str| {
        let mut wire = legacy.clone();
        let step = &mut wire["graph"]["nodes"][0];
        step["project"] = json!(project);
        step["start_folder"] = json!(folder);
        if let Some(space) = space {
            step["space"] = json!(space);
        }
        let definition = decode(&wire);
        let encoded = serde_json::to_value(&definition).expect("encode pinned declaration");
        let step = &encoded["graph"]["nodes"][0];
        assert_eq!(step["project"], json!(project));
        assert_eq!(step.get("space"), space.map(|s| json!(s)).as_ref());
        assert_eq!(step["start_folder"], json!(folder));
        definition.content_hash()
    };
    let named = pinned("alpha", Some("review"), "/work/shared");
    assert_ne!(named, pinned("beta", Some("review"), "/work/shared"));
    assert_ne!(named, pinned("alpha", Some("build"), "/work/shared"));
    let default_alpha = pinned("alpha", None, "/work/shared");
    assert_ne!(named, default_alpha);
    assert_ne!(default_alpha, pinned("beta", None, "/work/shared"));
    assert_ne!(named, pinned("alpha", Some("review"), "/work/other"));
}
