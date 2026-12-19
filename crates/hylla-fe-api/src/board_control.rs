//! The person's board control on the desktop and the phone: pin, edit, set a
//! card's kind or colour, read its history, and change the board's columns,
//! colours, card kinds, entry labels and Archived lane.
//!
//! Every card change goes through [`hylla_work::Board`], the same as the MCP
//! tools and the command line, so it writes the same line in the card's
//! history. Each is checked against the version the person was shown, so no
//! change lands on a card they did not see.

use hylla_settings::{BoardTags, SettingsDb, SettingsError};
use hylla_work::{Author, Board, ColumnChange, WorkGraph, WorkLimits};

use crate::dto::{
    ArchivedLaneRequest, BoardColumnRequest, BoardSessionRemoveRequest, BoardTagRequest,
    CardChangeOutcome, CardEditRequest, CardPinRequest, CardReparentRequest, CardStyleRequest,
    KanbanCardVersion, KanbanColumn, SubCardsRequest,
};
use crate::work_board::{CardChangeError, KanbanBoardError, changed, declared_columns, shown_card};

/// The `work.db` write a snapshot belongs to, as the board counts writes.
fn write_number(at: hylla_model::Snapshot) -> i64 {
    at.band()
}

/// The limits on what `by` writes: none on the length of the person's own
/// title and text, the declared `limits` for every other author.
fn writers_limits(limits: &WorkLimits, by: &Author) -> WorkLimits {
    if by.is_developer() {
        limits.without_text_limits()
    } else {
        *limits
    }
}

/// Pins the card the request names to the top of its column, or unpins it.
///
/// # Errors
/// [`CardChangeError`] naming the refusal.
pub async fn kanban_card_pin(
    work: &WorkGraph,
    settings: &SettingsDb,
    request: &CardPinRequest,
    by: Author,
) -> Result<CardChangeOutcome, CardChangeError> {
    let card = shown_card(work, &request.card_id, &request.card_version).await?;
    let pinned = Board::new(work, settings)
        .pin(&card, &by, request.pinned)
        .await
        .map_err(|e| CardChangeError::of(&request.card_id, e))?;
    Ok(changed(&pinned))
}

/// Changes the title or text of the card the request names. The earlier text
/// stays in the card's history.
///
/// The person's own title and text are never refused for size, so `limits`
/// bound them only when `by` is someone else.
///
/// # Errors
/// [`CardChangeError`] naming the refusal: a title or text over `limits`
/// from anyone but the person, a title that is not one plain line, or a card
/// changed since it was shown.
pub async fn kanban_card_edit(
    work: &WorkGraph,
    settings: &SettingsDb,
    limits: &WorkLimits,
    request: CardEditRequest,
    by: Author,
) -> Result<CardChangeOutcome, CardChangeError> {
    kanban_card_edit_with_locks(work, settings, None, limits, request, by).await
}

/// [`crate::board_control::kanban_card_edit`], where a change of who the card
/// goes to checks each name it adds by the board-name locks in `sessions`
/// ([`hylla_work::address_message`]): a name whose lock file is there and
/// free is refused, a name with no lock file is added with no note, and with
/// no folder every added name is stored with a note that it could not be
/// checked.
///
/// # Errors
/// As [`crate::board_control::kanban_card_edit`].
pub fn kanban_card_edit_with_locks(
    work: &WorkGraph,
    settings: &SettingsDb,
    sessions: Option<&std::path::Path>,
    limits: &WorkLimits,
    request: CardEditRequest,
    by: Author,
) -> impl Future<Output = Result<CardChangeOutcome, CardChangeError>> {
    // Boxed, so each caller up to the IPC command holds a pointer rather than copies of
    // this edit's whole state: in a debug build those copies pass a 2 MiB worker stack.
    Box::pin(card_edit_landing(
        work, settings, sessions, limits, request, by,
    ))
}

/// [`kanban_card_edit_with_locks`], unboxed.
async fn card_edit_landing(
    work: &WorkGraph,
    settings: &SettingsDb,
    sessions: Option<&std::path::Path>,
    limits: &WorkLimits,
    request: CardEditRequest,
    by: Author,
) -> Result<CardChangeOutcome, CardChangeError> {
    let limits = &writers_limits(limits, &by);
    let card = shown_card(work, &request.card_id, &request.card_version).await?;
    if request.make_project_owned {
        if request.title.is_some()
            || request.body.is_some()
            || request.links.is_some()
            || request.to.is_some()
            || request.editors.is_some()
        {
            return Err(CardChangeError::EditorsWithOther);
        }
        let adopted = Board::new(work, settings)
            .make_project_owned(&card, &by)
            .await
            .map_err(|e| CardChangeError::of(&request.card_id, e))?;
        return Ok(changed(&adopted));
    }
    if let Some(editors) = request.editors {
        if request.title.is_some()
            || request.body.is_some()
            || request.links.is_some()
            || request.to.is_some()
        {
            return Err(CardChangeError::EditorsWithOther);
        }
        let named = Board::new(work, settings)
            .set_editors(&card, &by, editors)
            .await
            .map_err(|e| CardChangeError::of(&request.card_id, e))?;
        return Ok(changed(&named));
    }
    if let Some(to) = request.to {
        if request.title.is_some() || request.body.is_some() || request.links.is_some() {
            return Err(CardChangeError::RecipientsWithText);
        }
        // Checked as the card's own picks are: against who made it, since a
        // card never reaches its maker, while the person changing it may be
        // one it goes to.
        let maker = work.maker(&card.id).await.map_err(CardChangeError::Work)?;
        // Only a name this change adds is a new message: a name the card
        // already reaches is not checked again.
        let reached = crate::card_write::addressed::<CardChangeError>(
            work,
            settings,
            sessions,
            &maker,
            Some(&request.card_id),
            &to,
            hylla_work::SendTerms {
                reached: &card.to,
                ..hylla_work::SendTerms::default()
            },
        )
        .await
        .or_else(|e| match e {
            // A card may go to no one, as one in the person's own column does.
            CardChangeError::Recipients(crate::card_write::RecipientError::NoneChosen) => {
                Ok(crate::card_write::Reached {
                    to: Vec::new(),
                    not_held: None,
                })
            }
            other => Err(other),
        })?;
        let set = Board::new(work, settings)
            .set_recipients_outcome(&card, &by, reached.to)
            .await
            .map_err(|e| CardChangeError::of(&request.card_id, e))?;
        let not_held = reached.not_held;
        return Ok(CardChangeOutcome {
            not_held,
            ..changed(&set.card)
        });
    }
    let Some(links) = request.links else {
        let (edited, dropped_links) = Board::new(work, settings)
            .edit_outcome(&card, &by, request.title, request.body, limits)
            .await
            .map_err(|e| CardChangeError::of(&request.card_id, e))?;
        return Ok(CardChangeOutcome {
            dropped_links,
            ..changed(&edited)
        });
    };
    let before: Vec<hylla_model::NodeId> = work
        .attachments_of(&card.id)
        .await
        .map_err(CardChangeError::Work)?
        .into_iter()
        .map(|n| n.id)
        .collect();
    crate::card_write::check_mentions(
        settings,
        &by,
        request.body.as_deref().unwrap_or(&card.body),
        &links,
    )
    .await
    .map_err(CardChangeError::Work)?;
    let (links, copies) = crate::card_write::item_links(work, settings, Some(&card.id), links)
        .await
        .map_err(|e| CardChangeError::Link(Box::new(e)))?;
    let edited = match Board::new(work, settings)
        .edit_with_links(&card, &by, request.title, request.body, Some(links), limits)
        .await
    {
        Ok(edited) => edited,
        Err(e) => {
            crate::card_write::remove_copies(&copies);
            return Err(CardChangeError::of(&request.card_id, e));
        }
    };
    // Each file this edit's links attached is the person's own pick, so
    // opening it asks nothing.
    for node in work
        .attachments_of(&edited.id)
        .await
        .map_err(CardChangeError::Work)?
    {
        if before.contains(&node.id) {
            continue;
        }
        let file = crate::work_board::file_of(&node).map_err(CardChangeError::Board)?;
        crate::work_board::trust_own_file(settings, file)
            .await
            .map_err(|e| CardChangeError::Board(e.into()))?;
    }
    Ok(changed(&edited))
}

/// Sets the kind or colour of the card the request names; an empty value
/// clears it.
///
/// # Errors
/// [`CardChangeError`] naming the refusal, an undeclared kind or colour
/// included.
pub async fn kanban_card_style(
    work: &WorkGraph,
    settings: &SettingsDb,
    request: CardStyleRequest,
    by: Author,
) -> Result<CardChangeOutcome, CardChangeError> {
    let card = shown_card(work, &request.card_id, &request.card_version).await?;
    let cleared = |given: Option<String>| given.map(|v| Some(v).filter(|v| !v.is_empty()));
    let styled = Board::new(work, settings)
        .style(&card, &by, cleared(request.kind), cleared(request.colour))
        .await
        .map_err(|e| CardChangeError::of(&request.card_id, e))?;
    Ok(changed(&styled))
}

/// Puts the card the request names under the card `parent_id`, or takes it
/// out from under its parent when `parent_id` is absent. Only the parent link
/// changes, and the card's history records it.
///
/// # Errors
/// [`CardChangeError::ParentRefused`] for a card under itself, a loop, or a
/// parent that is not a card on the board; [`CardChangeError::Drift`] for a
/// card changed since it was shown; a work-graph failure.
pub async fn kanban_card_reparent(
    work: &WorkGraph,
    settings: &SettingsDb,
    request: CardReparentRequest,
    by: Author,
) -> Result<CardChangeOutcome, CardChangeError> {
    let card = shown_card(work, &request.card_id, &request.card_version).await?;
    let parent = match &request.parent_id {
        None => None,
        Some(given) => {
            Some(
                crate::parse_node_id(given).map_err(|_| CardChangeError::ParentRefused {
                    why: crate::work_board::PARENT_GONE,
                })?,
            )
        }
    };
    let moved = Board::new(work, settings)
        .reparent(&card, &by, parent.as_ref())
        .await
        .map_err(|e| CardChangeError::of(&request.card_id, e))?;
    Ok(changed(&moved))
}

/// Every stored version of the card `card_id`, oldest first.
///
/// # Errors
/// [`CardChangeError::UnknownCard`] for an id that names no card, or a
/// work-graph failure.
pub async fn kanban_card_history(
    work: &WorkGraph,
    card_id: &str,
) -> Result<Vec<KanbanCardVersion>, CardChangeError> {
    let unknown = || CardChangeError::UnknownCard {
        card_id: card_id.to_owned(),
    };
    let id = crate::parse_node_id(card_id).map_err(|_| unknown())?;
    match work.node(&id).await {
        Ok(node) if node.kind == hylla_work::WorkNodeKind::Card => {}
        Ok(_)
        | Err(hylla_work::WorkError::Storage(hylla_storage::StorageError::NodeNotFound {
            ..
        })) => return Err(unknown()),
        Err(other) => return Err(CardChangeError::Work(other)),
    }
    Ok(work
        .history(&id)
        .await
        .map_err(CardChangeError::Work)?
        .into_iter()
        .map(|v| KanbanCardVersion {
            version: v.node.uuid.to_string(),
            author: v.node.author.as_str().to_owned(),
            title: v.node.title,
            body: v.node.body,
            column: v.node.column,
            archived: v.node.archived,
            pinned: v.node.pinned,
            kind: v.node.card_kind,
            colour: v.node.colour,
            written_seq: write_number(v.window.snapshot_start),
            replaced_seq: v.window.snapshot_end.map(write_number),
        })
        .collect())
}

/// Makes one change to the board's columns as `by` and returns every column
/// after it. A column still holding a card cannot be removed.
///
/// # Errors
/// [`CardChangeError::Declaration`] naming what the board declares,
/// [`CardChangeError::ColumnNotEmpty`] naming the cards, or a store failure.
pub async fn board_column_change(
    work: &WorkGraph,
    settings: &SettingsDb,
    request: BoardColumnRequest,
    by: hylla_work::Author,
) -> Result<Vec<KanbanColumn>, CardChangeError> {
    let (named, change) = match request {
        BoardColumnRequest::Add { name, label } => {
            (name.clone(), ColumnChange::Add { name, label })
        }
        BoardColumnRequest::Rename { name, label } => {
            (name.clone(), ColumnChange::Rename { name, label })
        }
        BoardColumnRequest::Reorder { names } => (String::new(), ColumnChange::Reorder { names }),
        BoardColumnRequest::Hide { name, hidden } => {
            (name.clone(), ColumnChange::Hide { name, hidden })
        }
        BoardColumnRequest::Private { name, private } => {
            (name.clone(), ColumnChange::Private { name, private })
        }
        BoardColumnRequest::Colour { name, colour } => {
            (name.clone(), ColumnChange::Colour { name, colour })
        }
        BoardColumnRequest::Remove { name } => (name.clone(), ColumnChange::Remove { name }),
    };
    Board::new(work, settings)
        .change_column(&change, &by)
        .await
        .map_err(|e| CardChangeError::of(&named, e))?;
    declared_columns(settings)
        .await
        .map_err(CardChangeError::Board)
}

/// Shows or hides the Archived lane.
///
/// # Errors
/// A store failure.
pub async fn board_archived_lane_set(
    settings: &SettingsDb,
    request: ArchivedLaneRequest,
) -> Result<ArchivedLaneRequest, CardChangeError> {
    let lane = settings
        .board_archived_lane_set(request.shown)
        .await
        .map_err(|e| CardChangeError::Board(KanbanBoardError::Settings(e)))?;
    Ok(ArchivedLaneRequest { shown: lane.shown })
}

/// Shows sub-cards as their own cards, or inside their parent.
///
/// # Errors
/// A store failure.
pub async fn board_sub_cards_set(
    settings: &SettingsDb,
    request: SubCardsRequest,
) -> Result<SubCardsRequest, CardChangeError> {
    let view = settings
        .board_sub_cards_set(request.separate)
        .await
        .map_err(|e| CardChangeError::Board(KanbanBoardError::Settings(e)))?;
    Ok(SubCardsRequest {
        separate: view.separate,
    })
}

/// Declares how many days a session stays in the recipient picker after it
/// last connected, and answers the window as stored, read back. A refused
/// window writes nothing.
///
/// # Errors
/// [`SettingsError::InvalidBoardNames`] for a window of no days, or a store
/// failure.
pub async fn board_sessions_set(
    settings: &SettingsDb,
    sessions: &hylla_settings::BoardSessions,
) -> Result<hylla_settings::BoardSessions, SettingsError> {
    settings.board_sessions_set(sessions).await?;
    settings.board_sessions().await?.ok_or_else(|| {
        SettingsError::CorruptRow(format!(
            "settings `{}` absent after a successful write",
            hylla_settings::BOARD_SESSIONS_KEY
        ))
    })
}

/// Takes a session that is not connected off the board: it leaves the
/// recipient picker, and the next session or writer under its name gets a new
/// id. What it wrote keeps the id it was written under. A session that
/// connects again under the name is listed again.
///
/// `sessions` is the data root's folder where each live session holds its
/// name ([`hylla_config::DataDirs::board_sessions`]). The core holds the
/// name while it is removed, so no session can start under it halfway
/// ([`hylla_settings::remove_free_living_board_identity`]).
///
/// # Errors
/// [`CardChangeError::NoSuchSession`] when no session has the name;
/// [`CardChangeError::SessionConnected`] while it is connected;
/// [`CardChangeError::SessionHeldByAgent`] while an agent Hylla started
/// holds a name of it; [`CardChangeError::SessionUnknown`] when either cannot
/// be told, or the removal could not be written.
pub async fn board_session_remove(
    settings: &SettingsDb,
    sessions: &std::path::Path,
    request: BoardSessionRemoveRequest,
) -> Result<BoardSessionRemoveRequest, CardChangeError> {
    use hylla_settings::BoardNameClaimError;
    match hylla_settings::remove_free_living_board_identity(settings, sessions, &request.name).await
    {
        Ok(Some(removed)) => Ok(BoardSessionRemoveRequest { name: removed.name }),
        Ok(None) => Err(CardChangeError::NoSuchSession { name: request.name }),
        Err(BoardNameClaimError::Taken { name, holder }) => {
            Err(CardChangeError::SessionConnected { name, holder })
        }
        Err(BoardNameClaimError::HeldByRecord {
            name,
            record_name,
            short_id,
        }) => Err(CardChangeError::SessionHeldByAgent {
            name,
            record_name,
            short_id,
        }),
        Err(source) => Err(CardChangeError::SessionUnknown {
            name: request.name,
            source,
        }),
    }
}

/// Makes one change to the board's colours, card kinds or entry labels.
///
/// # Errors
/// [`CardChangeError::Declaration`] naming the refusal: a colour still in
/// use, an undeclared colour for a kind or label, or a name a reader could
/// not tell apart; or a store failure.
pub async fn board_tag_change(
    settings: &SettingsDb,
    request: BoardTagRequest,
) -> Result<(), CardChangeError> {
    let declared = |e: SettingsError| match e {
        e @ (SettingsError::UnknownBoardDeclaration { .. }
        | SettingsError::InvalidBoardDeclaration { .. }
        | SettingsError::BoardDeclarationInUse { .. }) => CardChangeError::Declaration(e),
        other => CardChangeError::Board(KanbanBoardError::Settings(other)),
    };
    match request {
        BoardTagRequest::AddColour { name } => {
            settings.board_colour_add(&name).await.map_err(declared)?;
        }
        BoardTagRequest::RemoveColour { name } => {
            settings
                .board_colour_remove(&name)
                .await
                .map_err(declared)?;
        }
        BoardTagRequest::SetKind {
            name,
            label,
            colour,
        } => {
            settings
                .board_tag_declare(
                    BoardTags::CardKinds,
                    &name,
                    label.as_deref(),
                    colour.as_deref(),
                )
                .await
                .map_err(declared)?;
        }
        BoardTagRequest::RemoveKind { name } => {
            settings
                .board_tag_remove(BoardTags::CardKinds, &name)
                .await
                .map_err(declared)?;
        }
        BoardTagRequest::SetLabel {
            name,
            label,
            colour,
        } => {
            settings
                .board_tag_declare(
                    BoardTags::EntryLabels,
                    &name,
                    label.as_deref(),
                    colour.as_deref(),
                )
                .await
                .map_err(declared)?;
        }
        BoardTagRequest::RemoveLabel { name } => {
            settings
                .board_tag_remove(BoardTags::EntryLabels, &name)
                .await
                .map_err(declared)?;
        }
    }
    Ok(())
}

#[cfg(test)]
#[path = "board_control_size_tests.rs"]
mod size_tests;
