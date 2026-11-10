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

/// The orchestrator's other overrides are worded for it, but this one states
/// what a read leaves out, so it follows the registry word for word.
#[test]
fn orchestrator_card_history_description_equals_its_registry_summary() {
    let doc = shipped_document("orchestrator");
    assert_eq!(
        doc["tools"]["hylla_card_history"]["description"]["override"].as_str(),
        registry::find("hylla_card_history").map(|spec| spec.summary),
    );
}

/// An override replaces all a session reads of a tool's text, so a route it leaves out
/// is one that session never learns of. Ranges over every shipped ceiling, so a new one
/// overriding these tools is held to the same words.
#[test]
fn every_override_of_the_queue_writes_names_their_routes() {
    let mut overriding = Vec::new();
    for ceiling in hylla_settings::shipped_lagom_policies().expect("the shipped ceilings parse") {
        let doc = serde_json::to_value(&ceiling.policy).expect("a policy serializes");
        for (tool, words) in [
            (
                "hylla_assignment_set",
                &["close_handle", "repair_row", "no tool restores them"][..],
            ),
            (
                "hylla_board_holes",
                &["hidden_rows", "close_handle", "hidden_rows_withheld"][..],
            ),
        ] {
            let Some(text) = doc["tools"][tool]["description"]["override"].as_str() else {
                continue;
            };
            overriding.push((ceiling.name.clone(), tool));
            for word in words {
                assert!(
                    names_whole(text, word),
                    "`{}` overrides `{tool}` without naming `{word}`: {text}",
                    ceiling.name
                );
            }
        }
    }
    assert_eq!(
        overriding,
        [
            ("orchestrator".to_owned(), "hylla_assignment_set"),
            ("orchestrator".to_owned(), "hylla_board_holes"),
        ],
        "the population, so a range that matched nothing cannot pass"
    );
}

/// Whether `text` holds `words` with no word character on either side, so a name is
/// not found inside a longer one: `hidden_rows_withheld` is another field.
fn names_whole(text: &str, words: &str) -> bool {
    let in_a_word = |c: char| c.is_alphanumeric() || c == '_';
    text.match_indices(words).any(|(at, _)| {
        !text[..at].chars().next_back().is_some_and(in_a_word)
            && !text[at + words.len()..]
                .chars()
                .next()
                .is_some_and(in_a_word)
    })
}

#[test]
fn a_name_inside_a_longer_name_is_not_named() {
    assert!(!names_whole(
        "with hidden_rows_withheld true",
        "hidden_rows"
    ));
    assert!(!names_whole("not_hidden_rows here", "hidden_rows"));
    assert!(names_whole("the hidden_rows, then", "hidden_rows"));
    assert!(names_whole("hidden_rows", "hidden_rows"));
    assert!(names_whole(
        "and no tool restores them.",
        "no tool restores them"
    ));
}

/// A client before Claude Code 2.1.296 cut a tool's description at this many characters.
/// `every_tool_text_fits_what_an_older_client_keeps` holds the registry to the same
/// figure, from a test module this file cannot reach.
const OLDER_CLIENT_DESCRIPTION_CHARS: usize = 2_048;

/// Each `override` under `value` with where it stands, wherever a policy declares one.
fn overrides_in<'a>(value: &'a serde_json::Value, path: &str, found: &mut Vec<(String, &'a str)>) {
    match value {
        serde_json::Value::Object(fields) => {
            for (name, field) in fields {
                let here = format!("{path}.{name}");
                match field.as_str() {
                    Some(text) if name == "override" => found.push((here, text)),
                    _ => overrides_in(field, &here, found),
                }
            }
        }
        serde_json::Value::Array(items) => {
            for (index, item) in items.iter().enumerate() {
                overrides_in(item, &format!("{path}[{index}]"), found);
            }
        }
        _ => {}
    }
}

/// An override is all a session reads of a tool, so what lies past the limit reaches no
/// agent on an older client. An offender is named with its length, and the fix is shorter
/// text, never a higher limit.
#[test]
fn every_shipped_override_fits_what_an_older_client_keeps() {
    let mut measured = Vec::new();
    let mut over = Vec::new();
    for ceiling in hylla_settings::shipped_lagom_policies().expect("the shipped ceilings parse") {
        let doc = serde_json::to_value(&ceiling.policy).expect("a policy serializes");
        let mut found = Vec::new();
        overrides_in(&doc, &ceiling.name, &mut found);
        for (place, text) in found {
            let length = text.chars().count();
            if length > OLDER_CLIENT_DESCRIPTION_CHARS {
                over.push((place.clone(), length));
            }
            measured.push(place);
        }
    }
    for needed in [
        "orchestrator.tools.hylla_assignment_set.description.override",
        "orchestrator.tools.hylla_board_holes.description.override",
    ] {
        assert!(
            measured.iter().any(|place| place == needed),
            "the range must reach {needed}: {measured:?}"
        );
    }
    assert_eq!(over, Vec::new(), "past what an older client keeps");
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
