//! `hylla_board_get` with no card named, read from the whole work graph: every
//! open node and edge, and every card's first version. It serves a read whose
//! reply holds much of the board (no limit, a large limit, or `changed_since`),
//! which it reads in fewer steps than the card-scoped read. It is also the oracle
//! the card-scoped read is held equal to.

use super::*;

impl HyllaServer {
    /// [`run_board_get`](HyllaServer::run_board_get) for the whole board, as
    /// it reads when every row of the graph is read, at one write.
    pub(super) async fn board_get_whole(
        &self,
        work: &WorkGraph,
        params: &BoardGetParams,
    ) -> Result<BoardOutput, CardToolError> {
        const TOOL: &str = "hylla_board_get";
        let work_err = |source| CardToolError::work(TOOL, source);
        let mut head = work.head().await.map_err(work_err)?;
        // Read after the view, so every card in it has its first version here.
        let created = work
            .first_versions(WorkNodeKind::Card)
            .await
            .map_err(work_err)?;
        let ahead = self.decisions_ahead(TOOL, work, &head).await?;
        let placed = Places::asked(params.include_position)
            .whole(&head, &created, &ahead)
            .map_err(work_err)?;
        // The person's own columns are not an agent's to see: their cards are
        // neither listed nor counted.
        let sight = self.sight(TOOL).await?;
        let mut visible = Vec::new();
        for id in head.ids_of(WorkNodeKind::Card) {
            if !sight
                .sees(&head, Some(&ahead), Subject::Card(&id))
                .map_err(work_err)?
            {
                continue;
            }
            let card = head.node(&id).map_err(work_err)?;
            let key = head.key(&id).map_err(work_err)?.to_owned();
            visible.push((key, card));
        }
        let mut filtered = BoardFilterReport {
            on_board: Some(visible.len()),
            threads_omitted: !params.includes_threads(),
            ..BoardFilterReport::default()
        };
        let mut archived = 0;
        let mut shown = Vec::with_capacity(visible.len());
        for (key, card) in visible {
            if card.archived && !params.include_archived {
                archived += 1;
            } else if let Some(columns) = &params.columns
                && !ahead
                    .column_of(
                        &card.id,
                        head.column_of(&card.id).map_err(work_err)?.as_deref(),
                    )
                    .is_some_and(|column| columns.iter().any(|c| c == column))
            {
                filtered.not_in_columns += 1;
            } else {
                shown.push((key, card));
            }
        }
        filtered.archived = Some(archived);
        // Only the shown cards' own columns' saved orders are read, so a bad order row of
        // another column fails nothing here.
        let placed = placed
            .with_saved(&head, &own_columns(shown.iter().map(|(_, card)| card)))
            .map_err(work_err)?;
        let names = self.names_for_links(TOOL).await?;
        // The cap applies to what passed the filters, so a card left out never
        // spends it.
        let limit = params.limit.map(|l| l as usize);
        let reached: Vec<_> = shown
            .iter()
            .take(
                limit
                    .filter(|_| params.changed_since.is_none())
                    .unwrap_or(usize::MAX),
            )
            .map(|(_, card)| card.id.clone())
            .collect();
        head.prepare_card_question_words(&sight, &reached)
            .await
            .map_err(work_err)?;
        let mut cards = Vec::with_capacity(shown.len());
        let shows = shows_in(&head, &ahead, &sight);
        for (key, card) in shown {
            let full = limit.is_some_and(|limit| cards.len() >= limit);
            if full && params.changed_since.is_none() {
                filtered.cut_by_limit += 1;
                continue;
            }
            let first = created.get(&card.id).ok_or_else(|| {
                work_err(WorkError::Corrupt {
                    id: card.id.clone(),
                    reason: "card at HEAD has no first version".to_owned(),
                })
            })?;
            let first_author = Some(&first.node.author);
            let first = first.window.snapshot_start;
            let place = placed.of_card(&head, &card, first).map_err(work_err)?;
            let mut view = card_view(
                &head,
                &key,
                &card.id,
                first,
                place,
                CardViewOptions {
                    first_author,
                    names: names.as_ref(),
                    sight: &sight,
                    shows: &shows,
                },
            )
            .await
            .map_err(work_err)?;
            // A decision ahead of the card's row changed what it reads, though
            // its seq has not moved yet.
            let decided = lay_decisions(&mut view, &card.id, &ahead, &placed);
            if params
                .changed_since
                .is_some_and(|since| view.updated_seq <= since)
                && !decided
            {
                filtered.unchanged += 1;
            } else if full {
                filtered.cut_by_limit += 1;
            } else {
                if filtered.threads_omitted {
                    view.omit_threads();
                }
                cards.push(view);
            }
        }
        Ok(BoardOutput {
            cards,
            truncated: filtered.cut_by_limit > 0,
            filtered,
        })
    }

    /// The whole-graph read alone, whatever the reply would hold: the oracle the
    /// card-scoped read is compared with.
    #[cfg(test)]
    pub(super) async fn run_board_get_whole(
        &self,
        params: BoardGetParams,
    ) -> Result<BoardOutput, CardToolError> {
        let work = self.work_for("hylla_board_get")?;
        self.board_get_whole(work, &params).await
    }
}
