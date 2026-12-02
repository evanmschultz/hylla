//! The open hook-kind registry seen from OUTSIDE the crate: a consumer declares
//! a kind, it runs, its declared result shape is enforced, and an undeclared
//! name is refused by name.

use hylla_workflow::{
    HookError, HookKindDecl, HookKindError, HookKindRegistry, HookLimits, HookRuntime, JsonShape,
};
use serde_json::json;

/// A kind no compiled list carries runs, and the shape its DECLARATION named is
/// what gets enforced.
#[test]
fn a_declared_kind_runs_and_keeps_its_declared_shape() {
    let kinds =
        HookKindRegistry::with_shipped(&[HookKindDecl::new("route_label", &[JsonShape::String])])
            .expect("declaration resolves");
    let hr = HookRuntime::with_kinds(HookLimits::default(), 1, kinds);

    assert_eq!(
        hr.invoke("route_label", "'fast'", &json!({})).unwrap(),
        json!("fast")
    );
    let err = hr
        .invoke("route_label", "42", &json!({}))
        .expect_err("declared shape is enforced");
    assert!(
        matches!(err, HookError::ResultSchema { ref kind, ref expected, got }
            if kind == "route_label" && expected == "string" && got == "number"),
        "got {err:?}"
    );
}

/// An undeclared name is refused loudly, naming it and the declared vocabulary.
#[test]
fn an_undeclared_kind_is_refused_by_name() {
    let hr = HookRuntime::new(HookLimits::default(), 1);
    let err = hr
        .invoke("route_label", "1", &json!({}))
        .expect_err("undeclared kind is refused");
    assert!(
        matches!(err, HookError::Kind(HookKindError::Unknown { ref name, ref declared })
            if name == "route_label" && declared == "fan_out|predicate|reduce"),
        "got {err:?}"
    );
}

/// The shipped seeds keep the contracts the compiled enum enforced.
#[test]
fn shipped_seeds_enforce_their_original_shapes() {
    let hr = HookRuntime::new(HookLimits::default(), 1);
    assert_eq!(
        hr.invoke("predicate", "1 === 1", &json!({})).unwrap(),
        json!(true)
    );
    assert_eq!(
        hr.invoke("fan_out", "[1,2]", &json!({})).unwrap(),
        json!([1, 2])
    );
    assert_eq!(
        hr.invoke("reduce", "({a:1})", &json!({})).unwrap(),
        json!({"a": 1})
    );
    for (kind, script, want) in [
        ("predicate", "42", "boolean"),
        ("fan_out", "({a:1})", "array"),
    ] {
        let err = hr
            .invoke(kind, script, &json!({}))
            .expect_err("seeded shape is enforced");
        match err {
            HookError::ResultSchema { expected, .. } => assert_eq!(expected, want, "kind={kind}"),
            other => panic!("kind={kind}: expected ResultSchema, got {other:?}"),
        }
    }
}
