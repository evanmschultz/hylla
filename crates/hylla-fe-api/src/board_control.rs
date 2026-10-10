//! The person's board control on the desktop and the phone: pin, edit, set a
//! card's kind or colour, read its history, and change the board's columns,
//! colours, card kinds, entry labels and Archived lane.
//!
//! Every card change goes through [`hylla_work::Board`], the same as the MCP
//! tools and the command line, so it writes the same line in the card's
//! thread. Each is checked against the version the person was shown, so no
//! change lands on a card they did not see.

use hylla_settings::{BoardTags, SettingsDb, SettingsError};
use hylla_work::{Author, Board, ColumnChange, WorkGraph, WorkLimits};

use crate::dto::{
    ArchivedLaneRequest, BoardColumnRequest, BoardTagRequest, CardChangeOutcome, CardEditRequest,
    CardPinRequest, CardStyleRequest, KanbanCardVersion, KanbanColumn,
};
use crate::work_board::{CardChangeError, KanbanBoardError, changed, declared_columns, shown_card};

/// The `work.db` write a snapshot belongs to, as the board counts writes.
fn write_number(at: hylla_model::Snapshot) -> i64 {
    at.value() / hylla_model::Snapshot::SCALE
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
/// # Errors
/// [`CardChangeError`] naming the refusal: a title or text over `limits`, a
/// title that is not one plain line, or a card changed since it was shown.
pub async fn kanban_card_edit(
    work: &WorkGraph,
    settings: &SettingsDb,
    limits: &WorkLimits,
    request: CardEditRequest,
    by: Author,
) -> Result<CardChangeOutcome, CardChangeError> {
    let card = shown_card(work, &request.card_id, &request.card_version).await?;
    let edited = Board::new(work, settings)
        .edit(&card, &by, request.title, request.body, limits)
        .await
        .map_err(|e| CardChangeError::of(&request.card_id, e))?;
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
            written_seq: write_number(v.window.version_start),
            replaced_seq: v.window.version_end.map(write_number),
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
