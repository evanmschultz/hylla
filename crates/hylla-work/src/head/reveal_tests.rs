//! Each clause of [`sends_whole_to`] on its own: the line must send its card
//! whole, be written by someone the reader is not, and be addressed to one of
//! the reader's names.

use hylla_model::NodeId;

use super::sends_whole_to;
use crate::{Author, BoardChange, WorkNode, WorkNodeKind};

fn names(list: &[&str]) -> Vec<String> {
    list.iter().map(|name| (*name).to_owned()).collect()
}

/// A move line written by `by` and addressed to `to`; it sent its card whole
/// when `revealed`.
fn line(by: &str, to: &[&str], revealed: bool) -> WorkNode {
    let id: NodeId =
        serde_json::from_value(serde_json::Value::String("line".to_owned())).expect("an id");
    let mut node = WorkNode::fresh(
        id,
        WorkNodeKind::Comment,
        Author::new(by).expect("author"),
        "Moved from Drafts to Ready.".to_owned(),
    );
    node.to = names(to);
    node.change = Some(BoardChange::Moved {
        from: "drafts".to_owned(),
        to: "ready".to_owned(),
        position: None,
        revealed,
        concealed: false,
    });
    node
}

#[test]
fn a_revealed_move_someone_else_sent_the_reader_sends_whole() {
    let sent = line("developer", &["orchestrator"], true);
    assert!(sends_whole_to(&sent, &names(&["orchestrator"])));
}

#[test]
fn the_readers_own_line_does_not_send_whole_to_them() {
    let own = line("orchestrator", &["orchestrator"], true);
    assert!(!sends_whole_to(&own, &names(&["orchestrator"])));
    let under_another_name = line("planner", &["orchestrator"], true);
    assert!(!sends_whole_to(
        &under_another_name,
        &names(&["orchestrator", "planner"])
    ));
}

#[test]
fn a_line_addressed_to_someone_else_only_does_not_send_whole_to_the_reader() {
    let elsewhere = line("developer", &["builder"], true);
    assert!(!sends_whole_to(&elsewhere, &names(&["orchestrator"])));
}

#[test]
fn a_move_that_did_not_reveal_does_not_send_whole() {
    let plain = line("developer", &["orchestrator"], false);
    assert!(!sends_whole_to(&plain, &names(&["orchestrator"])));
}

#[test]
fn a_reader_with_two_names_is_reached_by_the_second() {
    let sent = line("developer", &["orchestrator"], true);
    assert!(sends_whole_to(&sent, &names(&["planner", "orchestrator"])));
}
