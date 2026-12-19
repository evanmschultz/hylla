//! An agent's own title and text keep the declared limits on every route that
//! edits a card: `hylla_card_edit`, `hylla_card_patch` and the board batch's
//! `edit` step. A refused edit leaves the card's words as they were.

use super::needs_you_carry_tests::{AGENT, served_with_the_persons_long_card};
use super::*;

const KEY: &str = "agents-own";
const TITLE: &str = "The agent's card";
const BODY: &str = "Its own words.";
/// One character over the shipped title limit.
const TITLE_OVER: usize = 201;
/// One character over the shipped body limit.
const BODY_OVER: usize = 20_001;

/// A serve with the shipped limits and a card the agent made, with the
/// outline a patch of it names.
async fn served_with_the_agents_card() -> (HyllaServer, CardOutlineOutput) {
    let (server, _, _) = served_with_the_persons_long_card().await;
    server
        .run_card_create(CardCreateParams {
            card_id: Some(KEY.into()),
            author: AGENT.into(),
            column: "backlog".into(),
            title: TITLE.into(),
            body: BODY.into(),
            ..CardCreateParams::default()
        })
        .await
        .expect("the agent's card");
    let outline = server
        .run_card_outline(CardOutlineParams {
            card_key: KEY.into(),
        })
        .await
        .expect("its outline");
    (server, outline)
}

/// The card still holds the words it was made with.
async fn assert_kept(server: &HyllaServer, what: &str) {
    let work = server.work_graph().expect("work graph");
    let id = work.id_for(WorkNodeKind::Card, KEY).expect("id");
    let card = work.node(&id).await.expect("the card");
    assert_eq!(card.title.as_deref(), Some(TITLE), "{what}: title kept");
    assert_eq!(card.body, BODY, "{what}: text kept");
}

/// The op that puts `text` in place of the card's one paragraph.
fn replace_the_text(outline: &CardOutlineOutput, text: String) -> Vec<PatchOpWire> {
    vec![PatchOpWire {
        op: PatchOpKind::Replace,
        unit: PatchUnitWire {
            region_hash: outline.units[0].region_hash.clone(),
            lines: None,
        },
        text: Some(text),
    }]
}

/// An agent's `hylla_card_edit` to a title or a text one character over the
/// shipped limit is refused `too-long`, and the card keeps its words. Catches
/// the edit tool lifting the limits for an agent.
#[tokio::test]
async fn an_agents_edit_over_the_limit_is_refused() {
    let (server, _) = served_with_the_agents_card().await;
    for (title, body, what) in [
        (Some("t".repeat(TITLE_OVER)), None, "title"),
        (None, Some("b".repeat(BODY_OVER)), "body"),
    ] {
        let refused = server
            .run_card_edit(CardEditParams {
                card_key: KEY.into(),
                author: AGENT.into(),
                version: None,
                title,
                body,
                links: None,
                to: None,
                editors: None,
                make_project_owned: false,
            })
            .await
            .expect_err("an agent's long edit is refused");
        assert_eq!(refused.code(), "too-long", "{what}: {refused:?}");
        assert_kept(&server, what).await;
    }
}

/// An agent's `hylla_card_patch` to a title, or a text by unit, one character
/// over the shipped limit is refused `too-long`, and the card keeps its words.
/// Catches the patch tool lifting the limits for an agent.
#[tokio::test]
async fn an_agents_patch_over_the_limit_is_refused() {
    let (server, outline) = served_with_the_agents_card().await;
    let long_text = replace_the_text(&outline, "b".repeat(BODY_OVER));
    for (title, ops, what) in [
        (Some("t".repeat(TITLE_OVER)), Vec::new(), "title"),
        (None, long_text, "body"),
    ] {
        let refused = server
            .run_card_patch(CardPatchParams {
                card_key: KEY.into(),
                author: AGENT.into(),
                version: outline.version.clone(),
                title,
                ops,
                links_add: Vec::new(),
                links_remove: Vec::new(),
            })
            .await
            .expect_err("an agent's long patch is refused");
        assert_eq!(refused.code(), "too-long", "{what}: {refused:?}");
        assert_kept(&server, what).await;
    }
}

/// An agent's board batch `edit` step to a title, or a text by unit, one
/// character over the shipped limit is refused `too-long`, and the card keeps
/// its words. Catches the batch's edit lifting the limits for an agent.
#[tokio::test]
async fn an_agents_batch_edit_over_the_limit_is_refused() {
    let (server, outline) = served_with_the_agents_card().await;
    let long_text = replace_the_text(&outline, "b".repeat(BODY_OVER));
    for (title, patch, what) in [
        (Some("t".repeat(TITLE_OVER)), Vec::new(), "title"),
        (None, long_text, "body"),
    ] {
        let stopped = server
            .run_board_batch(BoardBatchParams {
                author: AGENT.into(),
                items: vec![BoardBatchItem::Edit {
                    card_key: KEY.into(),
                    version: outline.version.clone(),
                    title,
                    patch,
                    links_add: Vec::new(),
                    links_remove: Vec::new(),
                }],
            })
            .await
            .expect_err("an agent's long batch edit is refused");
        // Refused while planned, or stopped as the item is written.
        let code = match &stopped {
            CardToolError::BatchIncomplete { items, .. } => {
                items[0].error.as_ref().map(|e| e.hylla_error.as_str())
            }
            other => Some(other.code()),
        };
        assert_eq!(code, Some("too-long"), "{what}: {stopped:?}");
        assert_kept(&server, what).await;
    }
}
