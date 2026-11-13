//! Compatibility transport schemas must stay self-contained without losing wire constraints.

use serde_json::{Value, json};

use super::HyllaServer;
use crate::tools::{
    board_search::BoardSearchParams,
    card::{CardAckBatchParams, LinkWire},
};

fn input_schema(name: &str) -> Value {
    let tool = HyllaServer::combined_tool_router()
        .list_all()
        .into_iter()
        .find(|tool| tool.name == name)
        .unwrap_or_else(|| panic!("missing routed tool {name}"));
    serde_json::to_value(&*tool.input_schema).expect("serialize input schema")
}

fn reference_keywords(value: &Value, path: &str, found: &mut Vec<String>) {
    match value {
        Value::Object(object) => {
            for (key, child) in object {
                let child_path = format!("{path}/{}", key.replace('~', "~0").replace('/', "~1"));
                if matches!(key.as_str(), "$ref" | "$defs") {
                    found.push(child_path.clone());
                }
                reference_keywords(child, &child_path, found);
            }
        }
        Value::Array(array) => {
            for (index, child) in array.iter().enumerate() {
                reference_keywords(child, &format!("{path}/{index}"), found);
            }
        }
        _ => {}
    }
}

#[test]
fn every_combined_tool_input_schema_is_reference_free() {
    let tools = HyllaServer::combined_tool_router().list_all();
    assert!(
        tools.len() >= 100,
        "unexpectedly small router: {}",
        tools.len()
    );
    for name in [
        "hylla_board_search",
        "hylla_card_ack_batch",
        "hylla_card_comment",
    ] {
        assert!(tools.iter().any(|tool| tool.name == name), "missing {name}");
    }
    let mut failures = Vec::new();
    for tool in &tools {
        let schema = serde_json::to_value(&*tool.input_schema).expect("serialize schema");
        assert_eq!(schema["type"], "object", "{}: {schema}", tool.name);
        let mut paths = Vec::new();
        reference_keywords(&schema, "", &mut paths);
        if !paths.is_empty() {
            failures.push(format!("{}: {}", tool.name, paths.join(", ")));
        }
    }
    assert!(
        failures.is_empty(),
        "reference-free compatibility contract failed across {} tools:\n{}",
        tools.len(),
        failures.join("\n")
    );
}

#[test]
fn reference_scan_reaches_nested_arrays_and_definitions() {
    let mut paths = Vec::new();
    reference_keywords(
        &json!({"properties": {"x": {"anyOf": [{"items": {"$ref": "#/$defs/X"}}]}}, "$defs": {"X": {"type": "string"}}}),
        "",
        &mut paths,
    );
    paths.sort();
    assert_eq!(paths, ["/$defs", "/properties/x/anyOf/0/items/$ref"]);
    paths.clear();
    reference_keywords(
        &json!({"description": "$ref is prose", "type": "object"}),
        "",
        &mut paths,
    );
    assert!(paths.is_empty());
}

// These controls resolve local references so they test meaning both before and after normalization.
fn resolved<'a>(root: &'a Value, mut schema: &'a Value) -> &'a Value {
    let mut visited = std::collections::HashSet::new();
    while let Some(reference) = schema.get("$ref").and_then(Value::as_str) {
        assert!(
            visited.insert(reference),
            "recursive reference at {reference}"
        );
        let pointer = reference.strip_prefix('#').expect("local schema reference");
        schema = root
            .pointer(pointer)
            .unwrap_or_else(|| panic!("unresolved {reference}"));
    }
    schema
}

fn non_null<'a>(root: &'a Value, schema: &'a Value) -> &'a Value {
    let schema = resolved(root, schema);
    if let Some(arms) = schema.get("anyOf").and_then(Value::as_array) {
        let arms: Vec<_> = arms.iter().filter(|arm| arm["type"] != "null").collect();
        assert_eq!(arms.len(), 1, "expected nullable schema: {schema}");
        resolved(root, arms[0])
    } else {
        schema
    }
}

fn enum_strings(root: &Value, schema: &Value) -> Vec<String> {
    let schema = resolved(root, schema);
    let mut values: Vec<String> = if let Some(values) = schema.get("enum").and_then(Value::as_array)
    {
        values
            .iter()
            .map(|value| value.as_str().expect("string enum").to_owned())
            .collect()
    } else if let Some(value) = schema.get("const").and_then(Value::as_str) {
        vec![value.to_owned()]
    } else {
        schema["oneOf"]
            .as_array()
            .expect("enum or oneOf")
            .iter()
            .flat_map(|arm| enum_strings(root, arm))
            .collect()
    };
    values.sort();
    values
}

fn requires(schema: &Value, expected: &[&str]) {
    let mut actual: Vec<_> = schema["required"]
        .as_array()
        .expect("required fields")
        .iter()
        .map(|value| value.as_str().expect("field name"))
        .collect();
    actual.sort();
    let mut expected = expected.to_vec();
    expected.sort();
    assert_eq!(actual, expected, "{schema}");
}

#[test]
fn board_search_schema_preserves_state_and_mode_constraints() {
    let schema = input_schema("hylla_board_search");
    assert_eq!(schema["additionalProperties"], false);
    assert!(
        schema
            .get("required")
            .is_none_or(|fields| fields.as_array().is_some_and(Vec::is_empty))
    );
    assert_eq!(
        enum_strings(&schema, non_null(&schema, &schema["properties"]["mode"])),
        ["keyword", "mixed", "vector"]
    );
    let states = non_null(&schema, &schema["properties"]["states"]);
    let array_type = &states["type"];
    assert!(
        array_type == "array"
            || array_type
                .as_array()
                .is_some_and(|types| types.contains(&json!("array"))),
        "{states}"
    );
    assert_eq!(
        enum_strings(&schema, &states["items"]),
        ["active", "archived", "waiting"]
    );

    for mode in ["keyword", "vector", "mixed"] {
        for state in ["active", "archived", "waiting"] {
            serde_json::from_value::<BoardSearchParams>(json!({"mode": mode, "states": [state]}))
                .expect("declared values");
        }
    }
    for valid in [
        json!({}),
        json!({"mode": null, "states": null}),
        json!({"states": []}),
        json!({"all_reasons": true}),
        json!({"all_reasons": null}),
    ] {
        serde_json::from_value::<BoardSearchParams>(valid).expect("optional filters");
    }
    let all_reasons = &non_null(&schema, &schema["properties"]["all_reasons"])["type"];
    assert!(
        all_reasons == "boolean"
            || all_reasons
                .as_array()
                .is_some_and(|types| types.contains(&json!("boolean"))),
        "{schema}"
    );
    for invalid in [
        json!({"all_reasons": "yes"}),
        json!({"mode": "semantic"}),
        json!({"states": ["done"]}),
        json!({"states": ["active", "bogus"]}),
        json!({"states": "active"}),
        json!({"unknown": true}),
    ] {
        assert!(
            serde_json::from_value::<BoardSearchParams>(invalid.clone()).is_err(),
            "accepted {invalid}"
        );
    }
}

#[test]
fn ack_batch_schema_preserves_required_strict_item_objects() {
    let schema = input_schema("hylla_card_ack_batch");
    assert_eq!(schema["additionalProperties"], false);
    requires(&schema, &["items"]);
    let items = &schema["properties"]["items"];
    assert_eq!(items["type"], "array");
    let item = resolved(&schema, &items["items"]);
    requires(item, &["card_key", "item_id"]);
    assert_eq!(item["additionalProperties"], false);
    for field in ["card_key", "item_id"] {
        assert_eq!(item["properties"][field]["type"], "string");
    }
    serde_json::from_value::<CardAckBatchParams>(
        json!({"items": [{"card_key": "card", "item_id": "event"}]}),
    )
    .expect("valid batch wire");
    for invalid in [
        json!({}),
        json!({"items": [{"card_key": "card"}]}),
        json!({"items": [{"card_id": "card", "item_id": "event"}]}),
        json!({"items": [{"card_key": "card", "item_id": "event", "extra": true}]}),
        json!({"items": null}),
    ] {
        assert!(
            serde_json::from_value::<CardAckBatchParams>(invalid.clone()).is_err(),
            "accepted {invalid}"
        );
    }
}

#[test]
fn link_schema_preserves_tagged_targets_and_positive_line_bounds() {
    let schema = input_schema("hylla_card_comment");
    let link = resolved(&schema, &schema["properties"]["links"]["items"]);
    requires(link, &["key", "target"]);
    assert_eq!(link["additionalProperties"], false);
    let target = resolved(&schema, &link["properties"]["target"]);
    let variants = target["oneOf"]
        .as_array()
        .expect("tagged target alternatives");
    assert_eq!(variants.len(), 4);
    for (kind, field) in [
        ("card", "card_id"),
        ("comment", "node_id"),
        ("file", "path"),
        ("person", "name"),
    ] {
        let variant = variants
            .iter()
            .find(|variant| variant["properties"]["kind"]["const"] == kind)
            .expect("target variant");
        requires(variant, &["kind", field]);
        assert_eq!(variant["additionalProperties"], false);
        assert_eq!(variant["properties"][field]["type"], "string");
        if kind == "file" {
            let span = non_null(&schema, &variant["properties"]["lines"]);
            requires(span, &["start", "end"]);
            assert_eq!(span["additionalProperties"], false);
            for field in ["start", "end"] {
                assert_eq!(span["properties"][field]["type"], "integer");
                assert_eq!(span["properties"][field]["minimum"].as_f64(), Some(1.0));
            }
        }
        let mut wire = json!({"key": "ref", "target": {"kind": kind}});
        wire["target"][field] = json!("value");
        serde_json::from_value::<LinkWire>(wire).expect("valid target wire");
    }
    for target in [
        json!({"kind": "card"}),
        json!({"kind": "person", "card_id": "x"}),
        json!({"kind": "unknown", "name": "x"}),
        json!({"kind": "file", "path": "/source", "lines": {"start": 1}}),
        json!({"kind": "card", "card_id": "x", "extra": true}),
    ] {
        assert!(
            serde_json::from_value::<LinkWire>(json!({"key": "ref", "target": target})).is_err()
        );
    }
}
