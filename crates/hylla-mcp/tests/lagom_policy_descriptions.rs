//! Tool docs are GENERATED from the registry and never hand-maintained
//! (HYLLA.md §1). The shipped lagom ceilings carry a hand-written description
//! override per kept tool, so nothing but this lock stops the declaration a
//! spawned agent actually reads from drifting away from the registry it is
//! supposed to mirror.

use hylla_mcp::registry;

#[test]
fn enrichment_policy_descriptions_equal_their_registry_summaries() {
    assert_descriptions_mirror_the_registry("enrichment");
}

#[test]
fn summary_policy_descriptions_equal_their_registry_summaries() {
    assert_descriptions_mirror_the_registry("summary");
}

#[test]
fn concept_policy_descriptions_equal_their_registry_summaries() {
    assert_descriptions_mirror_the_registry("concept");
}

#[test]
fn concept_judge_policy_descriptions_equal_their_registry_summaries() {
    assert_descriptions_mirror_the_registry("concept-judge");
}

/// No shipped ceiling keeps an orchestrator-only settings tool: every ceiling
/// drops what it does not name, so a spawned agent can reach none of them.
#[test]
fn no_shipped_ceiling_keeps_an_orchestrator_only_tool() {
    let ceilings = hylla_settings::shipped_lagom_policies().expect("the shipped ceilings parse");
    assert!(!ceilings.is_empty(), "no ceilings read");
    for ceiling in ceilings {
        let doc = serde_json::to_value(&ceiling.policy).expect("a policy serializes");
        assert_eq!(doc["default_presence"], "drop", "{}", ceiling.name);
        for (wire_name, entry) in doc["tools"].as_object().expect("tools") {
            if entry["presence"] != "keep" {
                continue;
            }
            let spec = registry::find(wire_name)
                .unwrap_or_else(|| panic!("`{}` keeps unknown `{wire_name}`", ceiling.name));
            let settings_admin = spec.authority == hylla_mcp::AuthorityClass::Sm
                && wire_name.starts_with("hylla_settings");
            let its_own_shape = ceiling.name == "orchestrator"
                && ORCHESTRATOR_SHAPE_TOOLS.contains(&wire_name.as_str());
            assert!(
                !settings_admin || its_own_shape,
                "`{}` keeps the settings tool `{wire_name}`",
                ceiling.name
            );
        }
    }
}

/// The orchestrator changes how its own channel reaches it (DL-482 item 3); the
/// tools write only its own row, and no other ceiling keeps them.
const ORCHESTRATOR_SHAPE_TOOLS: [&str; 2] = [
    "hylla_settings_board_channel_shape_get",
    "hylla_settings_board_channel_shape_set",
];

/// The seeded orchestrator reaches the shape tools, and only it does.
#[test]
fn the_seeded_orchestrator_keeps_the_shape_tools() {
    for ceiling in hylla_settings::shipped_lagom_policies().expect("the shipped ceilings parse") {
        let doc = serde_json::to_value(&ceiling.policy).expect("a policy serializes");
        for tool in ORCHESTRATOR_SHAPE_TOOLS {
            assert_eq!(
                doc["tools"][tool]["presence"] == "keep",
                ceiling.name == "orchestrator",
                "`{}` and `{tool}`",
                ceiling.name
            );
        }
    }
}

/// A cut item names `hylla_board_entry_get` to read the rest of an entry, so
/// every ceiling that acknowledges a channel item keeps that one read.
#[test]
fn every_policy_that_acks_keeps_the_entry_read() {
    let mut acking = 0;
    for ceiling in hylla_settings::shipped_lagom_policies().expect("the shipped ceilings parse") {
        let doc = serde_json::to_value(&ceiling.policy).expect("a policy serializes");
        if doc["tools"]["hylla_card_ack"]["presence"] != "keep" {
            continue;
        }
        acking += 1;
        assert_eq!(
            doc["tools"]["hylla_board_entry_get"]["presence"], "keep",
            "`{}` acknowledges an item it could not read the rest of",
            ceiling.name
        );
    }
    assert!(acking >= 4, "the acking ceilings are read: {acking}");
}

/// The shipped ceiling `name` as its stored document, read through the same
/// accessor a spawn resolves it by.
fn shipped_document(name: &str) -> serde_json::Value {
    let entry = hylla_settings::shipped_lagom_policies()
        .expect("the shipped ceilings parse")
        .into_iter()
        .find(|p| p.name == name)
        .unwrap_or_else(|| panic!("the `{name}` ceiling ships"));
    serde_json::to_value(&entry.policy).expect("a policy serializes")
}

fn assert_descriptions_mirror_the_registry(name: &str) {
    let doc = shipped_document(name);
    let tools = doc["tools"]
        .as_object()
        .unwrap_or_else(|| panic!("`{name}` declares no tools object"));

    // A vacuous pass would read identically to a real one.
    assert!(
        !tools.is_empty(),
        "`{name}` declares no tools — the lock would assert nothing"
    );

    let mut checked = 0usize;
    for (wire_name, entry) in tools {
        let spec = registry::find(wire_name).unwrap_or_else(|| {
            panic!("`{name}` keeps `{wire_name}`, which is not a registry wire name")
        });
        let declared = entry["description"]["override"]
            .as_str()
            .unwrap_or_else(|| panic!("`{name}` gives `{wire_name}` no description override"));
        assert_eq!(
            declared, spec.summary,
            "`{name}` description for `{wire_name}` has drifted from registry::REGISTRY"
        );
        checked += 1;
    }

    assert_eq!(checked, tools.len());
}
