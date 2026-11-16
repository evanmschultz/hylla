//! Card mode finds a card by the words typed, not only by one unbroken run of
//! its title.

use super::tests::world;
use super::*;

const SPEED: &str = "Speed 5: the board on the phone keeps threads";

#[test]
fn every_typed_word_finds_a_title_word_in_any_order() {
    assert_eq!(rank_title("board speed", SPEED), Some(3));
    assert_eq!(rank_title("board spee", SPEED), Some(3));
}

#[test]
fn words_in_the_titles_order_rank_above_any_order() {
    assert_eq!(rank_title("speed boa", SPEED), Some(2));
}

#[test]
fn a_start_or_an_unbroken_run_ranks_as_before() {
    assert_eq!(rank_title("speed", SPEED), Some(0));
    assert_eq!(rank_title("the board", SPEED), Some(1));
    assert_eq!(rank_title("", SPEED), Some(0));
}

#[test]
fn only_the_last_word_may_be_a_beginning() {
    assert_eq!(rank_title("bord", SPEED), None);
    assert_eq!(rank_title("board xyz", SPEED), None);
    assert_eq!(rank_title("boa speed", SPEED), None);
}

#[test]
fn punctuation_splits_title_words() {
    assert!(rank_title("speed 5", "Speed 5: the board").is_some());
    assert!(rank_title("q vax", "Q: vax: measure first").is_some());
}

/// Through the real read: both cards that hold the words, the one that starts
/// with them first, and never a card in a column the writer may not see.
#[tokio::test]
async fn the_picker_finds_cards_by_their_words() {
    let w = world(&[("a.txt", b"a\n")]).await;
    w.settings
        .board_column_add("ideas", Some("Ideas"))
        .await
        .expect("add");
    w.settings
        .board_column_set_private("ideas", true)
        .await
        .expect("private");
    w.card(
        "speed",
        "Speed 5: the board on the phone",
        "todo",
        &["planner"],
    )
    .await;
    w.card("notes", "Board speed notes", "todo", &["planner"])
        .await;
    w.card("other", "Unrelated", "todo", &["planner"]).await;
    w.card("secret", "Board speed secret", "ideas", &[]).await;

    let page = w
        .page_in(LinkMode::Card, None, None, "Board speed", None, 50)
        .await
        .expect("page");
    let titles: Vec<&str> = page
        .items
        .iter()
        .filter_map(|c| match c {
            LinkCandidate::Card { title, .. } => Some(title.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(
        titles,
        ["Board speed notes", "Speed 5: the board on the phone"],
        "no private title, no unrelated card"
    );
    assert_eq!(page.total, Some(2));
}
