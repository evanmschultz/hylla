use hylla_workflow::{ValidationCode, WorkflowDefinition, definition_json_schema, validate};
use serde_json::{Value, json};

fn legacy() -> Value {
    json!({
        "id": "review-flow",
        "name": "Review",
        "schema_version": hylla_workflow::DEFINITION_SCHEMA_VERSION,
        "graph": {"nodes": [], "edges": []}
    })
}

fn metadata() -> Value {
    json!({
        "axes": {"metadata": {"states": ["draft", "accepted"]}},
        "transitions": [{
            "id": "accept",
            "from": {"state": "draft"},
            "to": {"state": "accepted"},
            "guards": [{"kind": "predicate", "expression": "hylla.input.blockers.length === 0"}],
            "effects": []
        }],
        "invariants": [],
        "resolution": {"kind": "predicate", "expression": "hylla.input.binding.state === 'accepted'"}
    })
}

fn declaration(board: Value) -> Value {
    let mut value = legacy();
    value["board"] = board;
    value
}

fn parse(value: Value) -> WorkflowDefinition {
    serde_json::from_value(value).expect("declared board semantics must reach the typed definition")
}

fn valid(value: Value) -> WorkflowDefinition {
    let definition = parse(value);
    validate(&definition).expect("well-formed board declaration must validate");
    definition
}

fn malformed(value: Value) {
    assert!(serde_json::from_value::<WorkflowDefinition>(value).is_err());
}

fn refuses(value: Value, code: ValidationCode, path: &str) {
    let definition = parse(value);
    let errors = validate(&definition).expect_err("invalid semantics were accepted");
    assert!(
        errors
            .iter()
            .any(|error| error.code == code && error.path == path),
        "wrong refusal: {errors:?}"
    );
}

#[test]
fn legacy_unbound_definition_retains_its_wire_bytes() {
    let original = legacy();
    let definition = valid(original.clone());
    let serialized = serde_json::to_value(&definition).unwrap();
    assert!(serialized.get("board").is_none());
    assert_eq!(serialized, original);
    assert_eq!(
        serde_json::to_vec(&definition).unwrap(),
        serde_json::to_vec(&original).unwrap()
    );
}

#[test]
fn board_axes_admit_metadata_placement_and_combined_without_a_mode_switch() {
    let state = metadata();
    let placement = json!({
        "axes": {"placement": {"columns": ["triage", "shelf"]}},
        "transitions": [{
            "id": "shelve", "from": {"column": "triage"},
            "to": {"column": "shelf"}, "guards": [], "effects": []
        }],
        "invariants": [],
        "resolution": {"kind": "predicate", "expression": "hylla.input.card.column === 'shelf'"}
    });
    let mut combined = state.clone();
    combined["axes"]["placement"] = placement["axes"]["placement"].clone();
    combined["invariants"] = json!([{
        "kind": "predicate",
        "expression": "(hylla.input.binding.state === 'accepted') === (hylla.input.card.column === 'shelf')"
    }]);
    combined["transitions"][0]["from"]["column"] = json!("triage");
    combined["transitions"][0]["to"]["column"] = json!("shelf");
    for board in [state, placement, combined] {
        let definition = valid(declaration(board.clone()));
        assert_eq!(serde_json::to_value(definition).unwrap()["board"], board);
    }
}

#[test]
fn board_semantics_participate_in_the_existing_definition_hash() {
    let board = metadata();
    let original = valid(declaration(board.clone()));
    let mut changed = board;
    changed["resolution"]["expression"] = json!("false");
    let changed = valid(declaration(changed));
    assert_ne!(original.content_hash(), changed.content_hash());
    let restored = parse(serde_json::to_value(&original).unwrap());
    assert_eq!(original.content_hash(), restored.content_hash());
}

#[test]
fn composite_declaration_parser_preserves_board_and_locates_malformed_board() {
    let value = declaration(metadata());
    let library = hylla_workflow::CompositeLibrary::new();
    let definition = library
        .resolve(&value)
        .expect("board survives declaration lowering");
    validate(&definition).unwrap();
    assert_eq!(
        serde_json::to_value(definition).unwrap()["board"],
        value["board"]
    );
    let mut malformed = value;
    malformed["board"]["resolution"]["unexpected"] = json!(true);
    assert!(library.resolve(&malformed).is_err());
}

#[test]
fn board_requires_an_axis_and_explicit_resolution() {
    let mut no_axes = metadata();
    no_axes["axes"] = json!({});
    refuses(
        declaration(no_axes),
        ValidationCode::BoardAxisInvalid,
        "board/axes",
    );
    let mut no_resolution = metadata();
    no_resolution.as_object_mut().unwrap().remove("resolution");
    malformed(declaration(no_resolution));
}

#[test]
fn board_rejects_unknown_states_columns_and_duplicate_transition_identity() {
    let mut unknown_state = metadata();
    unknown_state["transitions"][0]["to"]["state"] = json!("not-declared");
    refuses(
        declaration(unknown_state),
        ValidationCode::BoardEndpointInvalid,
        "board/transitions/0/to/state",
    );
    let mut undeclared_axis = metadata();
    undeclared_axis["transitions"][0]["to"]["column"] = json!("shelf");
    refuses(
        declaration(undeclared_axis),
        ValidationCode::BoardEndpointInvalid,
        "board/transitions/0/to/column",
    );
    let mut duplicate = metadata();
    let transition = duplicate["transitions"][0].clone();
    duplicate["transitions"]
        .as_array_mut()
        .unwrap()
        .push(transition);
    refuses(
        declaration(duplicate),
        ValidationCode::BoardIdentityInvalid,
        "board/transitions/1",
    );
}

#[test]
fn command_pending_policy_is_explicit_and_unknown_capabilities_refuse() {
    for permission in [None, Some("refuse"), Some("record_blocked")] {
        let mut board = metadata();
        let mut effect = json!({
            "id": "release-receipt",
            "capability": "command",
            "payload": {"argv": ["review-helper"]}
        });
        if let Some(permission) = permission {
            effect["when_unavailable"] = json!(permission);
        }
        board["transitions"][0]["effects"] = json!([effect]);
        let definition = valid(declaration(board));
        let wire = serde_json::to_value(definition).unwrap();
        let retained = &wire["board"]["transitions"][0]["effects"][0];
        assert_eq!(retained["capability"], "command");
        assert_eq!(retained["when_unavailable"], permission.unwrap_or("refuse"));
    }
    for (field, invalid) in [
        ("when_unavailable", json!("retry_later")),
        ("when_unavailable", json!(null)),
        ("when_unavailable", json!(true)),
        ("capability", json!("arbitrary_handler")),
    ] {
        let mut board = metadata();
        let mut effect = json!({
            "id": "publish", "capability": "command",
            "when_unavailable": "record_blocked", "payload": {}
        });
        effect[field] = invalid;
        board["transitions"][0]["effects"] = json!([effect]);
        malformed(declaration(board));
    }
}

#[test]
fn board_predicate_contract_rejects_unknown_and_non_boolean_hook_kinds() {
    for kind in ["undeclared_guard", "reduce", "fan_out"] {
        let mut board = metadata();
        board["resolution"]["kind"] = json!(kind);
        refuses(
            declaration(board),
            ValidationCode::BoardPredicateInvalid,
            "board/resolution/kind",
        );
    }
    let mut blank = metadata();
    blank["resolution"]["expression"] = json!(" ");
    refuses(
        declaration(blank),
        ValidationCode::BoardPredicateInvalid,
        "board/resolution/expression",
    );
}

#[test]
fn declared_boolean_kinds_apply_to_guards_invariants_and_resolution() {
    let mut value = declaration(metadata());
    value["hook_kinds"] = json!([{"name": "is_ready", "result": ["boolean"]}]);
    value["board"]["resolution"]["kind"] = json!("is_ready");
    value["board"]["invariants"] = json!([{"kind": "is_ready", "expression": "true"}]);
    valid(value.clone());
    value["hook_kinds"][0]["result"] = json!(["boolean", "object"]);
    refuses(
        value,
        ValidationCode::BoardPredicateInvalid,
        "board/invariants/0/kind",
    );

    let mut board = metadata();
    board["transitions"][0]["guards"][0]["kind"] = json!("fan_out");
    refuses(
        declaration(board),
        ValidationCode::BoardPredicateInvalid,
        "board/transitions/0/guards/0/kind",
    );
    let mut value = declaration(metadata());
    value["hook_kinds"] = json!([{"name": "predicate", "result": ["object"]}]);
    refuses(
        value,
        ValidationCode::BoardPredicateInvalid,
        "board/resolution/kind",
    );
}

#[test]
fn axes_endpoints_and_effect_identities_have_semantic_refusals() {
    for states in [
        json!([]),
        json!(["draft", "draft"]),
        json!([" "]),
        json!([" draft"]),
    ] {
        let mut board = metadata();
        board["axes"]["metadata"]["states"] = states.clone();
        let (code, path) = if states.as_array().unwrap().is_empty() {
            (
                ValidationCode::BoardAxisInvalid,
                "board/axes/metadata/states",
            )
        } else {
            (
                ValidationCode::BoardIdentityInvalid,
                if states.as_array().unwrap().len() == 2 {
                    "board/axes/metadata/states/1"
                } else {
                    "board/axes/metadata/states/0"
                },
            )
        };
        refuses(declaration(board), code, path);
    }
    let mut board = metadata();
    board["axes"]["placement"] = json!({"columns": ["shelf"]});
    board["transitions"][0]["to"]["column"] = json!("absent");
    refuses(
        declaration(board),
        ValidationCode::BoardEndpointInvalid,
        "board/transitions/0/to/column",
    );
    let mut board = metadata();
    board["transitions"][0]["to"] = json!({});
    refuses(
        declaration(board),
        ValidationCode::BoardEndpointInvalid,
        "board/transitions/0/to",
    );
    let mut board = metadata();
    board["transitions"][0]["effects"] = json!([
        {"id": "same", "capability": "publication", "payload": {}},
        {"id": "same", "capability": "command", "payload": {}}
    ]);
    refuses(
        declaration(board),
        ValidationCode::BoardIdentityInvalid,
        "board/effects/1",
    );
}

#[test]
fn nested_unknown_fields_and_publication_pending_permission_are_malformed() {
    for pointer in [
        "",
        "/axes",
        "/axes/metadata",
        "/transitions/0",
        "/transitions/0/from",
        "/resolution",
        "/transitions/0/guards/0",
    ] {
        let mut board = metadata();
        board
            .pointer_mut(pointer)
            .unwrap()
            .as_object_mut()
            .unwrap()
            .insert("unexpected".into(), json!(true));
        malformed(declaration(board));
    }
    let mut board = metadata();
    board["transitions"][0]["effects"] = json!([{
        "id": "command-looking-name", "capability": "publication", "payload": {},
        "when_unavailable": "record_blocked"
    }]);
    malformed(declaration(board));
}

#[test]
fn combined_axes_do_not_require_pair_invariants_or_both_axis_effects() {
    let mut board = metadata();
    board["axes"]["placement"] = json!({"columns": ["triage", "shelf"]});
    board["transitions"].as_array_mut().unwrap().push(json!({
        "id": "shelve", "from": {"column": "triage"}, "to": {"column": "shelf"},
        "guards": [], "effects": [{"id": "publish", "capability": "publication", "payload": {"event": "shelved"}}]
    }));
    let definition = valid(declaration(board.clone()));
    assert_eq!(serde_json::to_value(definition).unwrap()["board"], board);
}

#[test]
fn generated_definition_schema_exposes_board_contract() {
    let schema = serde_json::to_value(definition_json_schema()).unwrap();
    assert!(schema["properties"].get("board").is_some());
}
