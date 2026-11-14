//! An archived card is in no column's order, so no board read gives it a
//! `saved_order_index`, even while its column's saved order still lists it. On both
//! board-file formats. Card core-agent-read-returns-sort-key-not-counted-place-2026-11-13.

use super::*;

/// Archiving writes no order row, and moving another card out of the column saves the
/// rest of its list again, the archived card included, after its archive. Read with
/// `include_archived`, by name, by page and whole, by default and asking, that card has
/// `archived: true` and no `saved_order_index`, while a kept card of the same column has
/// one. This catches a read that indexes an archived card.
#[tokio::test]
async fn an_archived_card_the_saved_order_lists_has_no_index_on_any_route() {
    for format in BOARD_FORMATS {
        let rig = Rig::new(format).await;
        let server = &rig.server;
        Scene::ListsCardsGone.lay(&rig).await;
        let listed = lists(server, "backlog", "third").await;
        assert!(listed, "{format}: control, it is listed");
        let all = |params: BoardGetParams| BoardGetParams {
            include_archived: true,
            ..params
        };
        let keys: Vec<String> = ["first", "third"].map(String::from).into();
        for asked in [None, ASKED] {
            for (route, read) in [
                (
                    "named",
                    server.run_board_get(all(named(&keys, asked))).await,
                ),
                ("page", server.run_board_get_scoped(all(page(asked))).await),
                ("whole", server.run_board_get_whole(all(every(asked))).await),
            ] {
                let cards = cards_of(read.expect("read"));
                let of = |key: &str| cards.iter().find(|c| c["card_id"] == key).expect(key);
                let (gone, kept) = (of("third"), of("first"));
                let what = format!("{format} {route}, asked {asked:?}");
                assert_eq!(gone["archived"], true, "{what}: control, {gone}");
                assert_eq!(gone.get("saved_order_index"), None, "{what}: {gone}");
                assert!(
                    kept.get("saved_order_index").is_some(),
                    "{what}: control, {kept}"
                );
            }
        }
    }
}
