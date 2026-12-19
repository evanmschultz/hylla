//! `hylla_board_get` with `card_ids`: the named cards alone, at one write. Their facts are
//! read in one statement and their threads in one batch, so twenty named cards cost about
//! what one does, not twenty times as much. When a batch read fails, the cards are read
//! one by one instead, as each was read alone, so a refusal names the same card and says
//! the same words whichever card is damaged.

use super::*;

impl HyllaServer {
    /// [`run_board_get`](Self::run_board_get) for cards named by key: the same cards at one
    /// write, costing what those cards hold, their columns' saved-order rows, and every
    /// card of their columns under `include_position`. No other card is read, so its
    /// report holds no count of the board and a damaged card elsewhere costs it nothing.
    pub(super) async fn board_get_named(
        &self,
        work: &WorkGraph,
        card_ids: &[String],
        params: &BoardGetParams,
    ) -> Result<BoardOutput, CardToolError> {
        const TOOL: &str = "hylla_board_get";
        let work_err = |source| CardToolError::work(TOOL, source);
        let at = work.high_water().await.map_err(work_err)?;
        // Reading the decisions asks only the pin.
        let pin = work
            .recipient_items_head_at(Vec::new(), at)
            .await
            .map_err(work_err)?;
        let ahead = self.decisions_ahead(TOOL, work, &pin).await?;
        let sight = self.sight(TOOL).await?;
        let column_of = |fact: &hylla_storage::WorkCardFacts| {
            ahead
                .column_of(
                    &fact.id,
                    fact.column.as_deref().or(fact.step_column.as_deref()),
                )
                .map(str::to_owned)
        };
        let admitted = |fact: &hylla_storage::WorkCardFacts| {
            sight.sees_place(Place::Card {
                column: column_of(fact).as_deref(),
            })
        };
        let mut read = named_facts(work, card_ids, at, &admitted).await?;
        read.sort_by(|a, b| a.id.as_str().cmp(b.id.as_str()));
        read.dedup_by(|a, b| a.id == b.id);
        // Left out with no word, a card the caller named would read as a success with
        // nothing to show, and this read holds no count of the archived to say so.
        if !params.include_archived
            && let Some(fact) = read.iter().find(|fact| fact.archived)
        {
            return Err(CardToolError::NamedCardArchived {
                tool: TOOL,
                card_id: fact.key.clone(),
            });
        }
        let placed = Places::asked(params.include_position)
            .around(work, &read, &ahead, at)
            .await
            .map_err(work_err)?;
        let mut filtered = BoardFilterReport {
            threads_omitted: !params.includes_threads(),
            ..BoardFilterReport::default()
        };
        let mut shown = Vec::new();
        for fact in &read {
            if let Some(columns) = &params.columns
                && !column_of(fact).is_some_and(|column| columns.contains(&column))
            {
                filtered.not_in_columns += 1;
            } else {
                shown.push(fact);
            }
        }
        let names = self.names_for_links(TOOL).await?;
        let limit = params.limit.map(|l| l as usize);
        // Without `changed_since` every card viewed is kept, so the limit settles which
        // threads are read before any is.
        let viewed: Vec<NodeId> = shown
            .iter()
            .take(
                limit
                    .filter(|_| params.changed_since.is_none())
                    .unwrap_or(usize::MAX),
            )
            .map(|fact| fact.id.clone())
            .collect();
        let revised: Vec<_> = shown
            .iter()
            .take(viewed.len())
            .filter(|f| f.current_start != f.first_start)
            .map(|f| f.id.clone())
            .collect();
        let origins = work
            .first_card_authors_at(&revised, at)
            .await
            .map_err(work_err)?;
        // A failed batch is read again card by card below, which refuses as before.
        let batch = work.card_threads_batch_head_at(&viewed, at).await.ok();
        let mut cards = Vec::with_capacity(shown.len());
        for fact in shown {
            let full = limit.is_some_and(|limit| cards.len() >= limit);
            if full && params.changed_since.is_none() {
                filtered.cut_by_limit += 1;
                continue;
            }
            let alone;
            let head = match &batch {
                Some(head) => head,
                None => {
                    alone = work
                        .card_thread_head_at(&fact.id, at)
                        .await
                        .map_err(work_err)?;
                    &alone
                }
            };
            let mut view = card_view(
                head,
                &fact.key,
                &fact.id,
                fact.first_start,
                placed.of_fact(fact),
                CardViewOptions {
                    first_author: origins.get(&fact.id),
                    names: names.as_ref(),
                    sight: &sight,
                    shows: &shows_in(head, &ahead, &sight),
                },
            )
            .await
            .map_err(work_err)?;
            let decided = lay_decisions(&mut view, &fact.id, &ahead, &placed);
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

/// The facts of the card each of `card_ids` names among those `admitted`, in that order,
/// as [`named_card_facts`] reads each one. Every name taken as a whole key is read in one
/// statement; a name that is no whole key of an admitted card is then read alone, by the
/// start of a key. When the one statement fails, every name is read alone, in order, so
/// the refusal is the one the first failing name gives.
///
/// # Errors
/// As [`named_card_facts`].
async fn named_facts(
    work: &WorkGraph,
    card_ids: &[String],
    at: Snapshot,
    admitted: &impl Fn(&hylla_storage::WorkCardFacts) -> bool,
) -> Result<Vec<hylla_storage::WorkCardFacts>, CardToolError> {
    const TOOL: &str = "hylla_board_get";
    let keys: Vec<NodeId> = card_ids
        .iter()
        .filter(|named| check_named_key(TOOL, named).is_ok())
        .map(|named| work.card_id_named(named))
        .collect();
    // A failed statement is read again name by name below, which refuses as before.
    let exact: Option<HashMap<NodeId, hylla_storage::WorkCardFacts>> =
        work.card_facts_of_at(&keys, at).await.ok().map(|facts| {
            facts
                .into_iter()
                .map(|fact| (fact.id.clone(), fact))
                .collect()
        });
    let mut read = Vec::with_capacity(card_ids.len());
    for named in card_ids {
        check_named_key(TOOL, named)?;
        let found = exact
            .as_ref()
            .and_then(|exact| exact.get(&work.card_id_named(named)));
        let fact = match found {
            Some(fact) if admitted(fact) => fact.clone(),
            _ => named_card_facts(work, TOOL, named, at, admitted).await?,
        };
        read.push(fact);
    }
    Ok(read)
}
