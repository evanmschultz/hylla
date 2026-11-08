//! Reference-free input schemas for clients that require inline tool arguments.

use serde_json::{Map, Value};

#[derive(Debug, thiserror::Error, PartialEq)]
pub(crate) enum SchemaError {
    #[error("expected an object or boolean schema at {0}")]
    InvalidSchema(String),
    #[error("invalid schema keyword {keyword} at {path}")]
    InvalidKeyword { path: String, keyword: String },
    #[error("unsupported schema reference {0}")]
    ExternalReference(String),
    #[error("dangling schema reference {0}")]
    DanglingReference(String),
    #[error("cyclic schema reference {0}")]
    CyclicReference(String),
}

pub(crate) fn inline(root: &Map<String, Value>) -> Result<Map<String, Value>, SchemaError> {
    let root = Value::Object(root.clone());
    let expanded = expand(&root, &root, "#", &mut Vec::new())?;
    match expanded {
        Value::Object(object) => Ok(object),
        _ => Err(SchemaError::InvalidSchema("#".into())),
    }
}

fn expand(
    value: &Value,
    root: &Value,
    path: &str,
    active: &mut Vec<String>,
) -> Result<Value, SchemaError> {
    if value.is_boolean() {
        return Ok(value.clone());
    }
    let mut object = value
        .as_object()
        .cloned()
        .ok_or_else(|| SchemaError::InvalidSchema(path.into()))?;
    let invalid = |keyword: &str| SchemaError::InvalidKeyword {
        path: path.into(),
        keyword: keyword.into(),
    };
    // A new resource or dynamic scope cannot be flattened with root JSON pointers.
    for keyword in [
        "$id",
        "$dynamicRef",
        "$recursiveRef",
        "$anchor",
        "$dynamicAnchor",
    ] {
        if object.contains_key(keyword) {
            return Err(invalid(keyword));
        }
    }
    let reference = object.remove("$ref");
    for (keyword, child) in &mut object {
        let child_path = format!("{path}/{keyword}");
        match keyword.as_str() {
            "properties" | "patternProperties" | "$defs" | "definitions" | "dependentSchemas" => {
                let children = child.as_object_mut().ok_or_else(|| invalid(keyword))?;
                for (name, schema) in children {
                    *schema = expand(schema, root, &format!("{child_path}/{name}"), active)?;
                }
            }
            "allOf" | "anyOf" | "oneOf" | "prefixItems" => {
                let children = child.as_array_mut().ok_or_else(|| invalid(keyword))?;
                for (index, schema) in children.iter_mut().enumerate() {
                    *schema = expand(schema, root, &format!("{child_path}/{index}"), active)?;
                }
            }
            "items" if child.is_array() => {
                for (index, schema) in child.as_array_mut().expect("array").iter_mut().enumerate() {
                    *schema = expand(schema, root, &format!("{child_path}/{index}"), active)?;
                }
            }
            "not"
            | "if"
            | "then"
            | "else"
            | "contains"
            | "additionalProperties"
            | "propertyNames"
            | "additionalItems"
            | "items"
            | "unevaluatedProperties"
            | "unevaluatedItems"
            | "contentSchema" => {
                *child = expand(child, root, &child_path, active)?;
            }
            "dependencies" => {
                let children = child.as_object_mut().ok_or_else(|| invalid(keyword))?;
                for (name, schema) in children {
                    if !schema.is_array() {
                        *schema = expand(schema, root, &format!("{child_path}/{name}"), active)?;
                    }
                }
            }
            _ => {}
        }
    }
    // Definitions are removed only after all their schema references have resolved.
    object.remove("$defs");
    object.remove("definitions");
    let Some(reference) = reference else {
        return Ok(Value::Object(object));
    };
    let reference = reference.as_str().ok_or_else(|| invalid("$ref"))?;
    if !reference.starts_with("#/") {
        return Err(if reference == "#" {
            SchemaError::CyclicReference(reference.into())
        } else {
            SchemaError::ExternalReference(reference.into())
        });
    }
    if active.iter().any(|entry| entry == reference) {
        return Err(SchemaError::CyclicReference(reference.into()));
    }
    let target = root
        .pointer(&reference[1..])
        .ok_or_else(|| SchemaError::DanglingReference(reference.into()))?;
    active.push(reference.into());
    let target = expand(target, root, reference, active)?;
    active.pop();
    if object.is_empty() {
        return Ok(target);
    }
    // Annotation-only siblings do not add validation constraints. Keeping the target
    // shape also keeps ordinary object/enum controls visible to argument editors.
    if object.keys().all(|key| {
        matches!(
            key.as_str(),
            "title"
                | "description"
                | "default"
                | "examples"
                | "deprecated"
                | "readOnly"
                | "writeOnly"
                | "$comment"
        )
    }) && let Value::Object(mut target) = target.clone()
    {
        target.extend(object);
        return Ok(Value::Object(target));
    }
    // Keep evaluation-sensitive siblings outside allOf so they see target annotations.
    object
        .entry("allOf")
        .or_insert_with(|| Value::Array(Vec::new()))
        .as_array_mut()
        .expect("allOf validated above")
        .push(target);
    Ok(Value::Object(object))
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn normalized(schema: Value) -> Result<Value, SchemaError> {
        inline(schema.as_object().expect("root object")).map(Value::Object)
    }

    #[test]
    fn nested_repeated_and_escaped_references() {
        let actual = normalized(json!({
            "$defs": {"a/b~c": {"type": "string"}, "List": {"type": "array", "items": {"$ref": "#/$defs/a~1b~0c"}}},
            "type": "object", "properties": {
                "first": {"$ref": "#/$defs/List"}, "second": {"$ref": "#/$defs/List"}
            }
        })).expect("inline");
        let list = json!({"type": "array", "items": {"type": "string"}});
        assert_eq!(
            actual,
            json!({"type": "object", "properties": {"first": list, "second": list}})
        );
    }

    #[test]
    fn tuple_items_and_schema_dependencies_are_expanded() {
        assert_eq!(
            normalized(json!({
                "definitions": {"Name": {"type": "string"}},
                "type": "array", "items": [{"$ref": "#/definitions/Name"}, false]
            }))
            .expect("tuple items"),
            json!({"type": "array", "items": [{"type": "string"}, false]})
        );
        assert_eq!(
            normalized(json!({
                "$defs": {"Required": {"required": ["name"]}},
                "type": "object", "dependencies": {
                    "profile": {"$ref": "#/$defs/Required"},
                    "name": ["profile"]
                }
            }))
            .expect("schema and property dependencies"),
            json!({"type": "object", "dependencies": {
                "profile": {"required": ["name"]}, "name": ["profile"]
            }})
        );
    }

    #[test]
    fn validation_siblings_are_conjoined() {
        assert_eq!(
            normalized(json!({"$defs": {"N": {"type": "integer", "minimum": 5}},
                "$ref": "#/$defs/N", "minimum": 1, "maximum": 10
            }))
            .expect("inline"),
            json!({"allOf": [{"type": "integer", "minimum": 5}], "minimum": 1, "maximum": 10})
        );
        assert_eq!(
            normalized(
                json!({"$defs": {"Never": false}, "$ref": "#/$defs/Never", "type": "string"})
            )
            .expect("inline"),
            json!({"allOf": [false], "type": "string"})
        );
    }

    #[test]
    fn existing_conjunction_and_unevaluated_siblings_keep_their_scope() {
        assert_eq!(
            normalized(json!({
                "$defs": {"Object": {"properties": {"name": {"type": "string"}}}},
                "$ref": "#/$defs/Object", "allOf": [{"required": ["name"]}],
                "unevaluatedProperties": false
            }))
            .expect("inline"),
            json!({
                "allOf": [{"required": ["name"]}, {"properties": {"name": {"type": "string"}}}],
                "unevaluatedProperties": false
            })
        );
    }

    #[test]
    fn literal_user_data_is_not_schema() {
        let data = json!({"$ref": "https://example.invalid/data", "$defs": {"x": 1}});
        let schema = json!({"type": "object", "enum": [data], "default": data, "examples": [data]});
        assert_eq!(normalized(schema.clone()).expect("literal data"), schema);
    }

    #[test]
    fn cycles_dangling_external_and_invalid_schemas_fail() {
        for schema in [
            json!({"$defs": {"A": {"$ref": "#/$defs/A"}}, "$ref": "#/$defs/A"}),
            json!({"$defs": {"A": {"$ref": "#/$defs/B"}, "B": {"$ref": "#/$defs/A"}}, "$ref": "#/$defs/A"}),
        ] {
            assert!(matches!(
                normalized(schema),
                Err(SchemaError::CyclicReference(_))
            ));
        }
        assert!(matches!(
            normalized(json!({"$ref": "#/$defs/missing"})),
            Err(SchemaError::DanglingReference(_))
        ));
        assert!(matches!(
            normalized(json!({"$ref": "https://example.invalid/schema"})),
            Err(SchemaError::ExternalReference(_))
        ));
        assert!(matches!(
            normalized(json!({"$defs": {"Bad": 42}, "$ref": "#/$defs/Bad"})),
            Err(SchemaError::InvalidSchema(_))
        ));
        assert!(matches!(
            normalized(json!({"$ref": null})),
            Err(SchemaError::InvalidKeyword { .. })
        ));
        assert!(matches!(
            normalized(json!({"properties": []})),
            Err(SchemaError::InvalidKeyword { .. })
        ));
    }
}
