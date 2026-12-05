//! The limit each shipped agent type names keeps what its role needs on the board and no corpus
//! tool: a launched agent's board connection binds no corpus, and refuses a limit that keeps a
//! corpus tool.

use std::collections::BTreeSet;

use hylla_mcp::registry::{self, AuthorityClass, ToolCategory};
use serde_json::Value;

/// The shipped agent types, as the settings crate seeds them.
const SHIPPED_TYPES: &str = include_str!("../../../hylla-settings/seed/agent_types.json");

/// Every card and board read each shipped type's limit keeps. The queue reads in
/// [`QUEUE_READS`] are not among them: the queue is the orch's duty.
const BOARD_READS: [&str; 10] = [
    "hylla_board_columns",
    "hylla_board_entry_get",
    "hylla_board_get",
    "hylla_board_next",
    "hylla_board_pending",
    "hylla_board_search",
    "hylla_card_children",
    "hylla_card_get",
    "hylla_card_history",
    "hylla_card_outline",
];

/// The queue reads only the orch's limit keeps: the queue, its defects and the board text that
/// failed to embed.
const QUEUE_READS: [&str; 3] = [
    "hylla_board_embed_failed",
    "hylla_board_holes",
    "hylla_board_queue",
];

/// The board writes each shipped type's limit keeps: a comment, a new card, a question to the
/// developer, and the report of its own queue row.
const EVERY_TYPE_WRITES: [&str; 4] = [
    "hylla_assignment_report",
    "hylla_card_comment",
    "hylla_card_create",
    "hylla_question_ask",
];

/// Whether `tool` reads or writes the corpus, by its registry class.
fn reads_the_corpus(tool: &str) -> bool {
    let Some(spec) = registry::find(tool) else {
        return false;
    };
    matches!(
        spec.authority,
        AuthorityClass::R
            | AuthorityClass::RProjection
            | AuthorityClass::Wm
            | AuthorityClass::C
            | AuthorityClass::WgS
            | AuthorityClass::P
    )
}

/// The tools the shipped ceiling `name` keeps.
fn kept(name: &str) -> BTreeSet<String> {
    let ceiling = hylla_settings::shipped_lagom_policies()
        .expect("the shipped ceilings parse")
        .into_iter()
        .find(|c| c.name == name)
        .unwrap_or_else(|| panic!("the {name} ceiling ships"));
    let document = serde_json::to_value(&ceiling.policy).expect("a policy serializes");
    document["tools"]
        .as_object()
        .expect("tools")
        .iter()
        .filter(|(_, tool)| tool["presence"] == "keep")
        .map(|(tool, _)| tool.clone())
        .collect()
}

/// Each shipped type's name with the limit it names, in the shipped file's order.
fn shipped_limits() -> Vec<(String, String)> {
    let types: Value = serde_json::from_str(SHIPPED_TYPES).expect("the shipped types parse");
    types
        .as_array()
        .expect("a list")
        .iter()
        .map(|t| {
            let field = |key: &str| {
                t["declaration"][key]
                    .as_str()
                    .unwrap_or_else(|| panic!("a {key}"))
                    .to_owned()
            };
            (field("name"), field("lagom_limit"))
        })
        .collect()
}

/// The limit the shipped type `name` names.
fn limit_of(name: &str) -> String {
    shipped_limits()
        .into_iter()
        .find(|(shipped, _)| shipped == name)
        .map(|(_, limit)| limit)
        .unwrap_or_else(|| panic!("the shipped type {name}"))
}

/// Each shipped type's limit keeps no corpus tool, every board read, a comment, a new card, a
/// question to the developer and the report of its own queue row. Only the orch's limit keeps
/// the queue reads; it also keeps the answer, and the
/// verifier's, which is `board-agent`, keeps the card move. The researcher and orch roles read the
/// corpus too; those reads come with the corpus connection, which is not built. Control: the
/// shipped `gdd-editor` ceiling keeps a corpus tool by the same test.
///
/// Red: in `seed/lagom_policies.json`, drop `"hylla_question_ask": { "presence": "keep" }` from
/// the `builder` limit.
#[test]
fn every_shipped_type_limit_keeps_the_board_and_no_corpus_tool() {
    assert!(
        kept("gdd-editor").iter().any(|tool| reads_the_corpus(tool)),
        "control: the test finds a corpus tool where one is kept"
    );
    let limits = shipped_limits();
    let names: Vec<&str> = limits.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(
        names,
        ["builder", "researcher", "orch", "planner", "verifier"]
    );
    for (name, limit) in &limits {
        let kept = kept(limit);
        let corpus: Vec<&String> = kept.iter().filter(|tool| reads_the_corpus(tool)).collect();
        assert!(
            corpus.is_empty(),
            "{name}'s limit {limit} keeps the corpus tools {corpus:?}"
        );
        for tool in BOARD_READS.iter().chain(&EVERY_TYPE_WRITES) {
            assert!(kept.contains(*tool), "{name}'s limit {limit} keeps {tool}");
        }
        for tool in QUEUE_READS {
            assert_eq!(
                kept.contains(tool),
                name == "orch",
                "only the orch's limit keeps {tool}: {name}'s limit {limit}"
            );
        }
    }
    assert!(kept(&limit_of("orch")).contains("hylla_question_answer"));
    assert_eq!(limit_of("verifier"), "board-agent");
    assert!(kept(&limit_of("verifier")).contains("hylla_card_move"));
}

/// The researcher's and the orch's limits hold board tools only, until the corpus connection
/// brings their corpus reads; the orch's limit also holds [`TERMINAL_TOOLS`].
///
/// Red: in `seed/lagom_policies.json`, add `"hylla_skill_list": { "presence": "keep" }` to the
/// tools of the `researcher` limit.
#[test]
fn the_researcher_and_orch_limits_hold_board_tools_only() {
    for name in ["researcher", "orch"] {
        let limit = limit_of(name);
        let kept = kept(&limit);
        assert!(!kept.is_empty(), "{name}'s limit {limit} keeps something");
        for tool in kept
            .iter()
            .filter(|tool| !TERMINAL_TOOLS.contains(&tool.as_str()))
        {
            let spec = registry::find(tool)
                .unwrap_or_else(|| panic!("{limit} keeps {tool}, which is not a registry name"));
            assert_eq!(spec.category, ToolCategory::Work, "{limit} keeps {tool}");
        }
    }
}

/// The tools that launch agents and list or close the desktop's terminals. The agent type's
/// limit alone decides who calls them.
const TERMINAL_TOOLS: [&str; 3] = [
    "hylla_agent_launch",
    "hylla_terminal_close",
    "hylla_terminal_list",
];

/// Only the shipped orchestrator limit, which the shipped orch type names, keeps the tools that
/// launch agents and list or close terminals; every other shipped limit drops them.
///
/// Red: in `seed/lagom_policies.json`, drop `"hylla_terminal_close": { "presence": "keep" }`
/// from the `orchestrator` limit.
#[test]
fn only_the_orch_limit_keeps_launch_and_the_terminals() {
    assert_eq!(limit_of("orch"), "orchestrator");
    let ceilings = hylla_settings::shipped_lagom_policies().expect("the shipped ceilings parse");
    assert!(ceilings.len() > 1, "control: other limits ship");
    for ceiling in ceilings {
        let kept = kept(&ceiling.name);
        for tool in TERMINAL_TOOLS {
            assert_eq!(
                kept.contains(tool),
                ceiling.name == "orchestrator",
                "the {} limit and {tool}",
                ceiling.name
            );
        }
    }
}
