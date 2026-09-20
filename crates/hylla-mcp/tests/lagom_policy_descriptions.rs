//! Tool docs are GENERATED from the registry and never hand-maintained
//! (HYLLA.md §1). The shipped lagom projections carry a hand-written
//! `description` per kept tool, so nothing but this lock stops the declaration
//! a spawned agent actually reads from drifting away from the registry it is
//! supposed to mirror.

use std::path::{Path, PathBuf};

use hylla_mcp::registry;

fn policy_path(file: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../packaging/lagom")
        .join(file)
}

#[test]
fn enrichment_policy_descriptions_equal_their_registry_summaries() {
    let path = policy_path("enrichment.toml");
    let text = std::fs::read_to_string(&path).expect("enrichment policy is shipped");
    let doc: toml::Table = text.parse().expect("enrichment policy parses");

    let tools = doc
        .get("tools")
        .and_then(toml::Value::as_table)
        .expect("enrichment policy declares a [tools] table");

    // A vacuous pass would read identically to a real one.
    assert!(
        !tools.is_empty(),
        "{} declares no tools — the lock would assert nothing",
        path.display()
    );

    let mut checked = 0usize;
    for (wire_name, entry) in tools {
        let spec = registry::find(wire_name).unwrap_or_else(|| {
            panic!(
                "{} keeps `{wire_name}`, which is not a registry wire name",
                path.display()
            )
        });
        let declared = entry
            .get("description")
            .and_then(toml::Value::as_str)
            .unwrap_or_else(|| {
                panic!(
                    "{} gives `{wire_name}` no string description",
                    path.display()
                )
            });
        assert_eq!(
            declared,
            spec.summary,
            "{} description for `{wire_name}` has drifted from registry::REGISTRY",
            path.display()
        );
        checked += 1;
    }

    assert_eq!(checked, tools.len());
}
