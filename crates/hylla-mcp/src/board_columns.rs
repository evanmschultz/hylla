//! The person's board columns, said in the tool list.
//!
//! A change to the columns is not sent as a message (DL-574 item 5): agents
//! learn the columns from their tool list, refreshed when the columns change,
//! and from every refusal. So each tool that takes a column says the columns
//! as they are when the list is read, and a serve with a board channel tells
//! its client to read the list again when they change ([`crate::board_channel`]).

use hylla_settings::{BoardColumnDecl, shown_column};

/// The tools that take or filter by a column, whose descriptions say the
/// columns as they are now.
pub const COLUMN_TOOLS: &[&str] = &[
    "hylla_board_get",
    "hylla_board_search",
    "hylla_card_create",
    "hylla_card_move",
    "hylla_board_columns",
];

/// The columns in display order, as one sentence: each by the words the
/// board shows and its id, with what limits it.
#[must_use]
pub(crate) fn columns_now(columns: &[BoardColumnDecl]) -> String {
    if columns.is_empty() {
        return "The person's board declares no columns now.".to_owned();
    }
    let each: Vec<String> = columns
        .iter()
        .map(|c| {
            let mut said = shown_column(c);
            let mut notes = Vec::new();
            if c.private {
                notes.push("the person's alone: agents never see its cards");
            }
            if c.needs_human {
                notes.push("a card entering it asks the person");
            }
            if c.hidden {
                notes.push("hidden on the person's board");
            }
            if !notes.is_empty() {
                said.push_str(&format!(" [{}]", notes.join("; ")));
            }
            said
        })
        .collect();
    format!(
        "The person's columns now, in order: {}. This list is read again whenever the columns change.",
        each.join(", ")
    )
}

/// Adds [`columns_now`] to the description of every tool in `tools` named
/// in [`COLUMN_TOOLS`].
pub(crate) fn advertise(tools: &mut [rmcp::model::Tool], columns: &[BoardColumnDecl]) {
    let said = columns_now(columns);
    for tool in tools
        .iter_mut()
        .filter(|t| COLUMN_TOOLS.contains(&t.name.as_ref()))
    {
        let before = tool.description.as_deref().unwrap_or_default();
        tool.description = Some(format!("{before} {said}").into());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn column(name: &str, label: Option<&str>) -> BoardColumnDecl {
        BoardColumnDecl {
            name: name.to_owned(),
            label: label.map(str::to_owned),
            position: 0,
            needs_human: false,
            hidden: false,
            private: false,
            colour: None,
            uuid: format!("uuid-{name}"),
        }
    }

    #[test]
    fn the_columns_are_said_in_order_with_their_words_ids_and_limits() {
        let mut drafts = column("drafts", Some("Drafts"));
        drafts.private = true;
        let mut waiting = column("waiting_on_human", Some("Waiting on you"));
        waiting.needs_human = true;
        waiting.hidden = true;
        let said = columns_now(&[column("backlog", Some("Backlog")), drafts, waiting]);
        assert_eq!(
            said,
            "The person's columns now, in order: Backlog (backlog), Drafts (drafts) [the person's alone: agents never see its cards], Waiting on you (waiting_on_human) [a card entering it asks the person; hidden on the person's board]. This list is read again whenever the columns change."
        );
    }

    #[test]
    fn only_the_tools_that_take_a_column_say_them() {
        let mut tools = crate::HyllaServer::combined_tool_router().list_all();
        let before: Vec<(String, Option<String>)> = tools
            .iter()
            .map(|t| {
                (
                    t.name.to_string(),
                    t.description.as_deref().map(str::to_owned),
                )
            })
            .collect();
        advertise(&mut tools, &[column("review", Some("Review"))]);
        let mut said = Vec::new();
        for (tool, (name, was)) in tools.iter().zip(before) {
            let now = tool.description.as_deref().map(str::to_owned);
            if now != was {
                assert!(
                    now.as_deref()
                        .is_some_and(|d| d.contains("Review (review)")),
                    "{name}: {now:?}"
                );
                said.push(name);
            }
        }
        said.sort();
        let mut want: Vec<String> = COLUMN_TOOLS.iter().map(|s| (*s).to_owned()).collect();
        want.sort();
        assert_eq!(
            said, want,
            "every column tool is served and says the columns"
        );
    }
}
