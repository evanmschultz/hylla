//! A valid call for any advertised tool, built from its own input schema:
//! every required property, each the first value its schema admits. The
//! tests that range over every tool a serve advertises call each with one.

// Each test binary compiles this module on its own, so a helper only some of
// them need is genuinely dead in the others.
#![allow(dead_code)]

use std::collections::BTreeSet;

use serde_json::{Map, Value};

/// `schema` with its local `$ref` followed to what it names.
pub fn resolve_schema<'a>(
    schema: &'a Value,
    root: &'a Value,
    wire_name: &str,
    path: &str,
    depth: usize,
) -> &'a Value {
    assert!(
        depth < 64,
        "{wire_name}: schema reference recursion exceeded 64 steps at {path}"
    );
    let Some(reference) = schema.get("$ref").and_then(Value::as_str) else {
        return schema;
    };
    let pointer = reference.strip_prefix('#').unwrap_or_else(|| {
        panic!("{wire_name}: non-local schema reference {reference:?} at {path}")
    });
    let target = root.pointer(pointer).unwrap_or_else(|| {
        panic!("{wire_name}: unresolved local schema reference {reference:?} at {path}")
    });
    resolve_schema(target, root, wire_name, path, depth + 1)
}

/// A value `schema` admits: every required property, each the first value
/// its own schema admits.
pub fn synthesize_valid(
    schema: &Value,
    root: &Value,
    wire_name: &str,
    path: &str,
    depth: usize,
) -> Value {
    let schema = resolve_schema(schema, root, wire_name, path, depth);
    if let Some(value) = schema.get("const") {
        return value.clone();
    }
    if let Some(value) = schema
        .get("enum")
        .and_then(Value::as_array)
        .and_then(|values| values.first())
    {
        return value.clone();
    }
    for union_key in ["anyOf", "oneOf"] {
        if let Some(branches) = schema.get(union_key).and_then(Value::as_array) {
            let branch = branches
                .iter()
                .find(|branch| {
                    !declared_types(branch, root, wire_name, path, depth + 1).contains("null")
                })
                .or_else(|| branches.first())
                .unwrap_or_else(|| panic!("{wire_name}: empty {union_key} at {path}"));
            return synthesize_valid(branch, root, wire_name, path, depth + 1);
        }
    }

    let type_name = match schema.get("type") {
        Some(Value::String(type_name)) => Some(type_name.as_str()),
        Some(Value::Array(type_names)) => type_names
            .iter()
            .filter_map(Value::as_str)
            .find(|type_name| *type_name != "null")
            .or(Some("null")),
        Some(other) => panic!("{wire_name}: schema type is not a string/array at {path}: {other}"),
        None if schema.get("properties").is_some() => Some("object"),
        None => None,
    }
    .unwrap_or_else(|| panic!("{wire_name}: schema has no constructible type at {path}: {schema}"));

    match type_name {
        "object" => {
            let properties = schema.get("properties").and_then(Value::as_object);
            let required = schema
                .get("required")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            let mut object = Map::new();
            for required_name in required {
                let required_name = required_name.as_str().unwrap_or_else(|| {
                    panic!("{wire_name}: non-string required entry at {path}: {required_name}")
                });
                let property = properties
                    .and_then(|properties| properties.get(required_name))
                    .unwrap_or_else(|| {
                        panic!("{wire_name}: required property {required_name:?} absent at {path}")
                    });
                let property_path = format!("{path}.properties.{required_name}");
                object.insert(
                    required_name.to_owned(),
                    synthesize_valid(property, root, wire_name, &property_path, depth + 1),
                );
            }
            Value::Object(object)
        }
        "array" => {
            let count = schema.get("minItems").and_then(Value::as_u64).unwrap_or(0);
            let items = schema
                .get("items")
                .unwrap_or_else(|| panic!("{wire_name}: array has no items schema at {path}"));
            Value::Array(
                (0..count)
                    .map(|index| {
                        synthesize_valid(
                            items,
                            root,
                            wire_name,
                            &format!("{path}.items[{index}]"),
                            depth + 1,
                        )
                    })
                    .collect(),
            )
        }
        "string" => {
            let min_length = schema.get("minLength").and_then(Value::as_u64).unwrap_or(0);
            let mut value = "summaries".to_owned();
            while value.chars().count() < min_length as usize {
                value.push('x');
            }
            Value::String(value)
        }
        "integer" => {
            let minimum = schema.get("minimum").and_then(Value::as_i64).unwrap_or(1);
            Value::Number(minimum.max(1).into())
        }
        "number" => {
            let minimum = schema.get("minimum").and_then(Value::as_f64).unwrap_or(1.0);
            Value::Number(
                serde_json::Number::from_f64(minimum.max(1.0))
                    .unwrap_or_else(|| panic!("{wire_name}: non-finite minimum at {path}")),
            )
        }
        "boolean" => Value::Bool(true),
        "null" => Value::Null,
        other => panic!("{wire_name}: unsupported schema type {other:?} at {path}"),
    }
}

/// Every JSON type `schema` declares it admits.
pub fn declared_types(
    schema: &Value,
    root: &Value,
    wire_name: &str,
    path: &str,
    depth: usize,
) -> BTreeSet<String> {
    let schema = resolve_schema(schema, root, wire_name, path, depth);
    let mut types = BTreeSet::new();
    match schema.get("type") {
        Some(Value::String(type_name)) => {
            types.insert(type_name.clone());
        }
        Some(Value::Array(type_names)) => {
            for type_name in type_names {
                let type_name = type_name.as_str().unwrap_or_else(|| {
                    panic!("{wire_name}: non-string union type at {path}: {type_name}")
                });
                types.insert(type_name.to_owned());
            }
        }
        Some(other) => panic!("{wire_name}: invalid type declaration at {path}: {other}"),
        None => {}
    }
    for union_key in ["anyOf", "oneOf"] {
        if let Some(branches) = schema.get(union_key).and_then(Value::as_array) {
            for branch in branches {
                types.extend(declared_types(branch, root, wire_name, path, depth + 1));
            }
        }
    }
    if schema.get("nullable") == Some(&Value::Bool(true)) {
        types.insert("null".to_owned());
    }
    if types.is_empty() && schema.get("properties").is_some() {
        types.insert("object".to_owned());
    }
    if types.is_empty()
        && let Some(first) = schema
            .get("enum")
            .and_then(Value::as_array)
            .and_then(|values| values.first())
    {
        types.insert(json_kind(first).to_owned());
    }
    types
}

/// The JSON type `value` is.
pub fn json_kind(value: &Value) -> &'static str {
    match value {
        Value::Null => "null",
        Value::Bool(_) => "boolean",
        Value::Number(number) if number.is_i64() || number.is_u64() => "integer",
        Value::Number(_) => "number",
        Value::String(_) => "string",
        Value::Array(_) => "array",
        Value::Object(_) => "object",
    }
}
