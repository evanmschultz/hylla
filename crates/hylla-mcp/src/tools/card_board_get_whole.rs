//! `hylla_board_get` with no card named, read from the whole work graph: every
//! open node and edge, and every card's first version. The oracle the
//! card-scoped read is held equal to; nothing outside the tests reaches it.

use super::*;

impl HyllaServer {
    /// [`run_board_get`](HyllaServer::run_board_get) for the whole board, as
    /// it reads when every row of the graph is read.
    pub(super) async fn run_board_get_whole(
        &self,
        params: BoardGetParams,
    ) -> Result<BoardOutput, CardToolError> {
        const TOOL: &str = "hylla_board_get";
        let work = self.work_for(TOOL)?;
        let work_err = |source| CardToolError::work(TOOL, source);
        let mut head = work.head().await.map_err(work_err)?;
        let created = work
            .first_versions(WorkNodeKind::Card)
            .await
            .map_err(work_err)?;
        let ahead = self.decisions_ahead(TOOL, work, &head).await?;
        let mut order = head.board_order(&created).map_err(work_err)?;
        ahead.reorder(&head, &mut order).map_err(work_err)?;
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
            threads_omitted: params.include_threads == Some(false),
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
        let names = self.names_for_links(TOOL).await?;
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
            let position = card
                .column
                .as_deref()
                .and_then(|column| order.position(column, &card.id));
            let mut view = card_view(
                &head,
                &key,
                &card.id,
                first.window.version_start,
                position,
                CardViewOptions {
                    names: names.as_ref(),
                    sight: &sight,
                    shows: &shows,
                },
            )
            .await
            .map_err(work_err)?;
            let decided = lay_decisions(&mut view, &card.id, &ahead, &order);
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
}
