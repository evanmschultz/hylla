use hylla_workflow::board_eval::{
    BoardEvaluationError, BoardEvaluationInput, evaluate_board_transition,
};
use hylla_workflow::{HookKindRegistry, HookLimits, HookRuntime, WorkflowDefinition, validate};
use serde_json::{Value, json};

fn definition(id: &str, axes: Value, from: Value, to: Value) -> WorkflowDefinition {
    let definition = serde_json::from_value(json!({
        "id": id, "name": id,
        "schema_version": hylla_workflow::DEFINITION_SCHEMA_VERSION,
        "graph": {"nodes": [], "edges": []},
        "board": {
            "axes": axes,
            "transitions": [{"id": "advance", "from": from, "to": to,
                "guards": [], "effects": []}],
            "invariants": [],
            "resolution": {"kind": "predicate", "expression": "false"}
        }
    }))
    .unwrap();
    validate(&definition).unwrap();
    definition
}

fn metadata() -> WorkflowDefinition {
    definition(
        "review",
        json!({"metadata": {"states": ["draft", "accepted"]}}),
        json!({"state": "draft"}),
        json!({"state": "accepted"}),
    )
}

fn placement() -> WorkflowDefinition {
    definition(
        "placement",
        json!({"placement": {"columns": ["triage", "shelf"]}}),
        json!({"column": "triage"}),
        json!({"column": "shelf"}),
    )
}

fn both() -> WorkflowDefinition {
    definition(
        "review",
        json!({"metadata": {"states": ["draft", "accepted"]},
        "placement": {"columns": ["triage", "shelf"]}}),
        json!({"state": "draft", "column": "triage"}),
        json!({"state": "accepted", "column": "shelf"}),
    )
}

fn predicate(expression: &str) -> hylla_workflow::BoardPredicate {
    hylla_workflow::BoardPredicate {
        kind: "predicate".into(),
        expression: expression.into(),
    }
}

fn input(definitions: &[WorkflowDefinition]) -> Value {
    json!({
        "card": {"id": "card-1", "version": 7, "column": "triage", "parent": "parent-1"},
        "bindings": definitions.iter().enumerate().map(|(index, def)| json!({
            "id": format!("binding-{index}"), "workflow_id": def.id,
            "definition_hash": def.content_hash(),
            "state": if def.board.as_ref().unwrap().axes.metadata.is_some() {
                json!("draft")
            } else { Value::Null }
        })).collect::<Vec<_>>(),
        "binding_id": "binding-0", "transition_id": "advance",
        "blockers": [], "evidence": []
    })
}

fn runtime(definition: &WorkflowDefinition) -> HookRuntime {
    HookRuntime::with_kinds(
        HookLimits::default(),
        19,
        HookKindRegistry::with_shipped(&definition.hook_kinds).unwrap(),
    )
}

fn evaluate(
    definitions: &[WorkflowDefinition],
    input: &Value,
) -> Result<Value, BoardEvaluationError> {
    let request: BoardEvaluationInput = serde_json::from_value(input.clone()).unwrap();
    let output = evaluate_board_transition(definitions, &request, &runtime(&definitions[0]))?;
    Ok(serde_json::to_value(output).unwrap())
}

fn expected(input: &Value, state: Option<&str>, column: &str) -> Value {
    let mut card = input["card"].clone();
    card["column"] = json!(column);
    let mut bindings = input["bindings"].clone();
    bindings[0]["state"] = json!(state);
    json!({"card": card, "bindings": bindings, "resolved": false, "effects": []})
}

#[test]
fn metadata_transition_preserves_placement_parent_and_other_bindings() {
    let definitions = [metadata(), placement()];
    let request = input(&definitions);
    assert_eq!(
        evaluate(&definitions, &request).unwrap(),
        expected(&request, Some("accepted"), "triage")
    );
}

#[test]
fn placement_transition_preserves_metadata_and_containment() {
    let definitions = [placement(), metadata()];
    let request = input(&definitions);
    assert_eq!(
        evaluate(&definitions, &request).unwrap(),
        expected(&request, None, "shelf")
    );
}

#[test]
fn explicitly_paired_transition_checks_invariant_on_result_not_old_state() {
    let mut definition = both();
    definition
        .board
        .as_mut()
        .unwrap()
        .invariants
        .push(predicate(
            "(hylla.input.binding.state === 'accepted') === (hylla.input.card.column === 'shelf')",
        ));
    let definitions = [definition];
    let request = input(&definitions);
    assert_eq!(
        evaluate(&definitions, &request).unwrap(),
        expected(&request, Some("accepted"), "shelf")
    );
}

#[test]
fn metadata_and_placement_alone_cannot_temporarily_break_declared_pair() {
    for metadata_only in [true, false] {
        let mut definition = both();
        let board = definition.board.as_mut().unwrap();
        board.invariants.push(predicate(
            "(hylla.input.binding.state === 'accepted') === (hylla.input.card.column === 'shelf')",
        ));
        if metadata_only {
            board.transitions[0].from.column = None;
            board.transitions[0].to.column = None;
        } else {
            board.transitions[0].from.state = None;
            board.transitions[0].to.state = None;
        }
        let definitions = [definition];
        let request = input(&definitions);
        assert!(matches!(
            evaluate(&definitions, &request),
            Err(BoardEvaluationError::InvariantRejected { .. })
        ));
    }
}

#[test]
fn every_retained_binding_constrains_shared_placement_in_either_iteration_order() {
    let mover = placement();
    let mut retained = metadata();
    retained
        .board
        .as_mut()
        .unwrap()
        .invariants
        .push(predicate("hylla.input.card.column !== 'shelf'"));
    let definitions = [mover, retained];
    let request = input(&definitions);
    for reverse in [false, true] {
        let mut request = request.clone();
        if reverse {
            request["bindings"].as_array_mut().unwrap().reverse();
        }
        assert!(
            matches!(evaluate(&definitions, &request), Err(BoardEvaluationError::InvariantRejected { binding_id, .. }) if binding_id == "binding-1")
        );
    }
    let mut allowed = definitions.clone();
    allowed[1].board.as_mut().unwrap().invariants[0] =
        predicate("hylla.input.binding.state === 'draft'");
    let request = input(&allowed);
    assert!(evaluate(&allowed, &request).is_ok());
}

#[test]
fn guard_reads_explicit_blocker_records_and_not_a_callers_ready_flag() {
    let mut definition = metadata();
    definition.board.as_mut().unwrap().transitions[0]
        .guards
        .push(predicate("hylla.input.blockers.length === 0"));
    let definitions = [definition];
    let clear = input(&definitions);
    assert!(evaluate(&definitions, &clear).is_ok());
    let mut blocked = clear;
    blocked["blockers"] =
        json!([{"card_id": "child-1", "binding_id": "child-binding", "state": "draft"}]);
    assert!(matches!(
        evaluate(&definitions, &blocked),
        Err(BoardEvaluationError::GuardRejected { .. })
    ));
    blocked["ready"] = json!(true);
    assert!(serde_json::from_value::<BoardEvaluationInput>(blocked).is_err());
}

#[test]
fn resolution_is_declared_and_observes_resulting_binding_not_column_names() {
    let mut definition = metadata();
    definition.board.as_mut().unwrap().resolution =
        predicate("hylla.input.binding.state === 'accepted'");
    let definitions = [definition];
    let request = input(&definitions);
    let mut result = expected(&request, Some("accepted"), "triage");
    result["resolved"] = json!(true);
    assert_eq!(evaluate(&definitions, &request).unwrap(), result);
}

#[test]
fn selected_binding_and_transition_must_exist_and_source_coordinates_must_match() {
    let definitions = [both()];
    for (field, value) in [("binding_id", "missing"), ("transition_id", "missing")] {
        let mut request = input(&definitions);
        request[field] = json!(value);
        assert!(evaluate(&definitions, &request).is_err());
    }
    for field in ["state", "column"] {
        let mut request = input(&definitions);
        if field == "state" {
            request["bindings"][0][field] = json!("accepted");
        } else {
            request["card"][field] = json!("shelf");
        }
        assert!(matches!(
            evaluate(&definitions, &request),
            Err(BoardEvaluationError::SourceMismatch { .. })
        ));
    }
}

#[test]
fn immutable_definition_pin_is_checked_for_selected_and_retained_bindings() {
    let definitions = [placement(), metadata()];
    assert!(evaluate(&definitions, &input(&definitions)).is_ok());
    for index in [0, 1] {
        let mut request = input(&definitions);
        let original_pin = request["bindings"][index]["definition_hash"]
            .as_u64()
            .unwrap();
        request["bindings"][index]["definition_hash"] = json!(original_pin ^ 1);
        assert!(matches!(
            evaluate(&definitions, &request),
            Err(BoardEvaluationError::DefinitionPinMismatch { binding_id })
                if binding_id == format!("binding-{index}")
        ));
    }
}

#[test]
fn definition_lookup_distinguishes_missing_workflow_from_wrong_pin() {
    let definitions = [metadata(), placement()];
    let mut request = input(&definitions);
    request["bindings"].as_array_mut().unwrap().truncate(1);
    for available in [&definitions[..1], &definitions[..]] {
        assert_eq!(
            evaluate(available, &request).unwrap(),
            expected(&request, Some("accepted"), "triage")
        );
        let mut wrong_pin = request.clone();
        wrong_pin["bindings"][0]["definition_hash"] = json!(definitions[0].content_hash() ^ 1);
        assert!(matches!(
            evaluate(available, &wrong_pin),
            Err(BoardEvaluationError::DefinitionPinMismatch { binding_id })
                if binding_id == "binding-0"
        ));
    }
    for available in [&definitions[1..], &definitions[..]] {
        let mut missing = request.clone();
        missing["bindings"][0]["workflow_id"] = json!("missing-workflow");
        assert!(matches!(
            evaluate(available, &missing),
            Err(BoardEvaluationError::DefinitionUnavailable { binding_id })
                if binding_id == "binding-0"
        ));
    }
}

#[test]
fn undeclared_metadata_state_is_refused_on_selected_and_retained_bindings() {
    let mut metadata = both();
    let transition = &mut metadata.board.as_mut().unwrap().transitions[0];
    transition.from.state = None;
    transition.to.column = None;
    validate(&metadata).unwrap();
    for definitions in [[metadata.clone(), placement()], [placement(), metadata]] {
        let request = input(&definitions);
        let index = definitions
            .iter()
            .position(|definition| definition.id == "review")
            .unwrap();
        assert_eq!(
            evaluate(&definitions, &request).unwrap(),
            expected(
                &request,
                if index == 0 { Some("accepted") } else { None },
                if index == 0 { "triage" } else { "shelf" }
            )
        );
        let mut invalid = request;
        invalid["bindings"][index]["state"] = json!("undeclared");
        assert!(matches!(
            evaluate(&definitions, &invalid),
            Err(BoardEvaluationError::InvalidInput { field })
                if field == format!("bindings/binding-{index}/state")
        ));
    }
}

#[test]
fn definition_pin_wire_is_an_unsigned_integer_not_a_string_encoding() {
    let definitions = [metadata()];
    let request = input(&definitions);
    let decoded: BoardEvaluationInput = serde_json::from_value(request.clone()).unwrap();
    assert_eq!(
        decoded.bindings[0].definition_hash,
        definitions[0].content_hash()
    );
    assert_eq!(serde_json::to_value(&decoded).unwrap(), request);

    for pin in [0, u64::MAX] {
        let mut request = request.clone();
        request["bindings"][0]["definition_hash"] = json!(pin);
        let decoded: BoardEvaluationInput = serde_json::from_value(request.clone()).unwrap();
        assert_eq!(decoded.bindings[0].definition_hash, pin);
        assert_eq!(serde_json::to_value(decoded).unwrap(), request);
    }
    for malformed in [
        json!(definitions[0].content_hash().to_string()),
        json!(format!("{:016x}", definitions[0].content_hash())),
        json!("not-the-retained-pin"),
        json!(-1),
        json!(1.5),
        Value::Null,
    ] {
        let mut request = request.clone();
        request["bindings"][0]["definition_hash"] = malformed;
        assert!(serde_json::from_value::<BoardEvaluationInput>(request).is_err());
    }
}

#[test]
fn nonboolean_and_throwing_predicates_are_hook_errors_not_truthy_acceptance() {
    for expression in [
        "({ready: true})",
        "'true'",
        "(() => { throw new Error('no'); })()",
    ] {
        let mut definition = metadata();
        definition.board.as_mut().unwrap().transitions[0]
            .guards
            .push(predicate(expression));
        let definitions = [definition];
        assert!(matches!(
            evaluate(&definitions, &input(&definitions)),
            Err(BoardEvaluationError::Hook { .. })
        ));
    }
}

#[test]
fn explicit_evidence_reaches_existing_boolean_hook_without_ambient_host_capabilities() {
    let mut definition = metadata();
    definition.board.as_mut().unwrap().transitions[0].guards.push(predicate(
        "hylla.input.evidence[0].node_id === 'proof-node' && hylla.input.evidence[0].snapshot === 'snapshot-4' && typeof process === 'undefined' && typeof require === 'undefined' && typeof fetch === 'undefined' && typeof hylla.spawn === 'undefined' && typeof hylla.settings === 'undefined' && typeof hylla.readFile === 'undefined'"));
    let definitions = [definition];
    let mut request = input(&definitions);
    request["evidence"] = json!([{"node_id": "proof-node", "snapshot": "snapshot-4"}]);
    assert!(evaluate(&definitions, &request).is_ok());
    request["evidence"][0]["snapshot"] = json!("snapshot-other");
    assert!(matches!(
        evaluate(&definitions, &request),
        Err(BoardEvaluationError::GuardRejected { .. })
    ));
}

#[test]
fn required_command_refuses_entire_proposal_even_after_a_publication() {
    let mut definition = metadata();
    definition.board.as_mut().unwrap().transitions[0].effects = serde_json::from_value(json!([
        {"id": "receipt", "capability": "publication", "payload": {"message": "accepted"}},
        {"id": "innocent-name", "capability": "command", "payload": {"argv": ["helper"]}}
    ]))
    .unwrap();
    let definitions = [definition];
    let request = input(&definitions);
    assert!(
        matches!(evaluate(&definitions, &request), Err(BoardEvaluationError::CommandUnavailable { effect_id }) if effect_id == "innocent-name")
    );
    let mut forged = request;
    forged["launch_authorized"] = json!(true);
    assert!(serde_json::from_value::<BoardEvaluationInput>(forged).is_err());
}

#[test]
fn permitted_command_is_only_a_visibly_blocked_intent_separate_from_board_result() {
    let mut definition = metadata();
    definition.board.as_mut().unwrap().transitions[0].effects = serde_json::from_value(json!([
        {"id": "publish-looking-name", "capability": "command", "when_unavailable": "record_blocked", "payload": {"argv": ["helper"]}},
        {"id": "receipt", "capability": "publication", "payload": {"message": "accepted"}}
    ])).unwrap();
    let definitions = [definition];
    let request = input(&definitions);
    let mut result = expected(&request, Some("accepted"), "triage");
    result["effects"] = json!([
        {"id": "publish-looking-name", "capability": "command", "payload": {"argv": ["helper"]}, "status": "blocked", "reason": "no launch authority"},
        {"id": "receipt", "capability": "publication", "payload": {"message": "accepted"}, "status": "pending"}
    ]);
    assert_eq!(evaluate(&definitions, &request).unwrap(), result);
}

#[test]
fn identity_fields_refuse_empty_and_surrounding_whitespace_with_exact_field() {
    let definitions = [metadata()];
    let mut request = input(&definitions);
    request["blockers"] =
        json!([{"card_id": "child-1", "binding_id": "child-binding", "state": "draft"}]);
    request["evidence"] = json!([{"node_id": "proof-node", "snapshot": "snapshot-4"}]);
    assert_eq!(
        evaluate(&definitions, &request).unwrap(),
        expected(&request, Some("accepted"), "triage")
    );
    for (pointer, expected_field) in [
        ("/card/id", "card/id"),
        ("/card/column", "card/column"),
        ("/card/parent", "card/parent"),
        ("/binding_id", "binding_id"),
        ("/transition_id", "transition_id"),
        ("/bindings/0/id", "bindings/id"),
        ("/bindings/0/workflow_id", "bindings/workflow_id"),
        ("/blockers/0/card_id", "blockers/card_id"),
        ("/blockers/0/binding_id", "blockers/binding_id"),
        ("/blockers/0/state", "blockers/state"),
        ("/evidence/0/node_id", "evidence/node_id"),
        ("/evidence/0/snapshot", "evidence/snapshot"),
    ] {
        let identity = request.pointer(pointer).unwrap().as_str().unwrap();
        for value in [String::new(), " \t\n".into(), format!(" \t{identity}\n ")] {
            let mut invalid = request.clone();
            *invalid.pointer_mut(pointer).unwrap() = json!(value);
            assert!(
                matches!(
                    evaluate(&definitions, &invalid),
                    Err(BoardEvaluationError::InvalidInput { field })
                        if field == expected_field
                ),
                "{pointer}: {value:?}"
            );
        }
    }
}

#[test]
fn malformed_context_is_refused_before_any_proposal() {
    let definitions = [metadata()];
    assert!(evaluate(&definitions, &input(&definitions)).is_ok());
    for field in [
        "duplicate_binding",
        "unknown_workflow",
        "invalid_state",
        "blank_evidence",
    ] {
        let mut request = input(&definitions);
        match field {
            "duplicate_binding" => {
                let duplicate = request["bindings"][0].clone();
                request["bindings"].as_array_mut().unwrap().push(duplicate);
            }
            "unknown_workflow" => request["bindings"][0]["workflow_id"] = json!("missing"),
            "invalid_state" => request["bindings"][0]["state"] = json!("undeclared"),
            "blank_evidence" => {
                request["evidence"] = json!([{"node_id": "proof", "snapshot": " "}])
            }
            _ => unreachable!(),
        }
        assert!(evaluate(&definitions, &request).is_err(), "{field}");
    }
}

#[test]
fn undeclared_effect_capabilities_and_nested_authority_flags_do_not_decode() {
    for capability in ["probe", "shell", "unknown"] {
        assert!(
            serde_json::from_value::<hylla_workflow::BoardEffect>(json!({
                "id": "receipt", "capability": capability, "payload": {}
            }))
            .is_err()
        );
    }
    let definitions = [metadata()];
    let mut request = input(&definitions);
    request["card"]["launch_authorized"] = json!(true);
    assert!(serde_json::from_value::<BoardEvaluationInput>(request).is_err());
}

#[test]
fn retained_binding_uses_its_own_pinned_boolean_registry() {
    let mut retained = metadata();
    retained.hook_kinds.push(hylla_workflow::HookKindDecl::new(
        "retained_check",
        &[hylla_workflow::JsonShape::Boolean],
    ));
    retained
        .board
        .as_mut()
        .unwrap()
        .invariants
        .push(hylla_workflow::BoardPredicate {
            kind: "retained_check".into(),
            expression: "hylla.input.binding.state === 'draft'".into(),
        });
    let definitions = [placement(), retained];
    assert!(evaluate(&definitions, &input(&definitions)).is_ok());
    let mut rejected = definitions.clone();
    rejected[1].board.as_mut().unwrap().invariants[0].expression = "false".into();
    assert!(matches!(evaluate(&rejected, &input(&rejected)),
        Err(BoardEvaluationError::InvariantRejected { binding_id, .. }) if binding_id == "binding-1"));
}

#[test]
fn publication_payload_cannot_grant_command_authority() {
    let mut definition = metadata();
    definition.board.as_mut().unwrap().transitions[0].effects = serde_json::from_value(json!([
        {"id": "receipt", "capability": "publication", "payload": {"argv": ["helper"], "launch_authorized": true}}
    ])).unwrap();
    let definitions = [definition];
    let result = evaluate(&definitions, &input(&definitions)).unwrap();
    assert_eq!(result["effects"][0]["capability"], "publication");
    assert_eq!(result["effects"][0]["status"], "pending");
    assert!(result["effects"][0].get("command_id").is_none());
}

#[test]
fn evaluation_is_replayable_and_does_not_mutate_the_request() {
    let definitions = [both()];
    let request = input(&definitions);
    let original = request.clone();
    let first = evaluate(&definitions, &request).unwrap();
    assert_eq!(evaluate(&definitions, &request).unwrap(), first);
    assert_eq!(request, original);
}
