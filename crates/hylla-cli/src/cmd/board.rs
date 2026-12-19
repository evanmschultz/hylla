//! `hylla board`: the person's board control from the command line, through
//! the same [`hylla_work::Board`] the app and the MCP tools use, so every
//! change writes the same line in the card's thread.
//!
//! Columns, colours, card kinds and entry labels are the user's declarations;
//! a change naming one the board lacks is refused with the board's own words
//! for what it has. A card is named by its key. A change is written as
//! `--author`, the person by default, so their changes reach the declared
//! recipients as the app's do. `hylla board agents` lists who runs now through the core's
//! read and only words its answer.

use anyhow::Context;
use clap::{Args, Subcommand};
use hylla_settings::{BoardTags, SettingsDb};
use hylla_work::{Author, Board, WorkGraph, WorkLimits, WorkNode, WorkNodeKind};
use serde::Serialize;
use serde_json::{Value, json};

use super::common;

/// `hylla board` arguments.
#[derive(Debug, Args)]
pub struct BoardArgs {
    /// Which board action to run.
    #[command(subcommand)]
    pub action: BoardAction,
}

/// `hylla board` actions.
#[derive(Debug, Subcommand)]
pub enum BoardAction {
    /// Lists the board's declarations: columns, card kinds, entry labels,
    /// colours, and whether the Archived lane shows.
    Columns,
    /// Changes one column.
    Column {
        /// Which column change to make.
        #[command(subcommand)]
        action: ColumnAction,
    },
    /// Shows or hides the Archived lane, last on the board.
    Archived {
        /// `show` or `hide`.
        #[arg(value_parser = ["show", "hide"])]
        shown: String,
    },
    /// Offers or withdraws a colour.
    Colour {
        /// Which colour change to make.
        #[command(subcommand)]
        action: TagAction,
    },
    /// Declares or removes a card kind.
    Kind {
        /// Which kind change to make.
        #[command(subcommand)]
        action: TagAction,
    },
    /// Declares or removes an entry label.
    Label {
        /// Which label change to make.
        #[command(subcommand)]
        action: TagAction,
    },
    /// Changes one card.
    Card {
        /// Which card change to make.
        #[command(subcommand)]
        action: CardAction,
    },
    /// Plans or executes a declared archived-card cleanup.
    PurgeArchived {
        /// Preserve cards with a current or historical card author in this list.
        #[arg(long = "keep-author", required = true)]
        keep_authors: Vec<String>,
        /// Also preserve cards with thread entries written by these authors.
        #[arg(long = "keep-commenter")]
        keep_commenters: Vec<String>,
        /// File of full card keys or eight-hex prefixes, one per line.
        #[arg(long)]
        keep_file: std::path::PathBuf,
        /// Print exact selection and kept reasons without changing the graph.
        #[arg(long)]
        dry_run: bool,
        /// Exact selection_hash returned by the reviewed dry run; required for execution.
        #[arg(long)]
        expected_selection: Option<String>,
        /// Project whose declared attachment folder may be quarantined.
        #[arg(long)]
        project: std::path::PathBuf,
    },
    /// "Your order": every column's cards, top first, and the archived cards.
    Order,
    /// Lists the agents running now: each one's name, its agent and the queue row it is on.
    Agents,
    /// Takes a session's name off the board.
    Name {
        /// Which name change to make.
        #[command(subcommand)]
        action: NameAction,
    },
}

/// One change to the board's names.
#[derive(Debug, Subcommand)]
pub enum NameAction {
    /// Takes one name off the board, so a new message to it is refused, or stored with a note when
    /// Hylla cannot read who runs. Refused while a living session or an agent Hylla started holds
    /// it.
    Remove {
        /// The session's name.
        name: String,
        /// Confirms the removal; it cannot be undone.
        #[arg(long)]
        yes: bool,
    },
}

/// One column change.
#[derive(Debug, Subcommand)]
pub enum ColumnAction {
    /// Adds a column after every other.
    Add {
        /// The id cards store; it cannot change later.
        name: String,
        /// The words the board shows for it.
        #[arg(long)]
        label: Option<String>,
    },
    /// Changes the words the board shows for a column.
    Rename {
        /// The column's id.
        name: String,
        /// The new words; omit to show the id.
        #[arg(long)]
        label: Option<String>,
    },
    /// Puts the columns in this order; name every column once.
    Order {
        /// Every column's id, left to right.
        #[arg(required = true)]
        names: Vec<String>,
    },
    /// Hides a column from the board.
    Hide {
        /// The column's id.
        name: String,
    },
    /// Shows a hidden column again.
    Show {
        /// The column's id.
        name: String,
    },
    /// Makes a column's cards the person's alone, or open to agents again.
    Private {
        /// The column's id.
        name: String,
        /// `true` or `false`.
        #[arg(action = clap::ArgAction::Set)]
        private: bool,
    },
    /// Gives a column one of the board's colours; omit it to clear.
    Colour {
        /// The column's id.
        name: String,
        /// A colour the board offers.
        colour: Option<String>,
    },
    /// Removes a column; refused while any card sits in it.
    Remove {
        /// The column's id.
        name: String,
    },
}

/// A change to a colour, card kind or entry label.
#[derive(Debug, Subcommand)]
pub enum TagAction {
    /// Declares one, or changes its words and colour.
    Set {
        /// Its id.
        name: String,
        /// The words shown for it (kinds and labels only).
        #[arg(long)]
        label: Option<String>,
        /// One of the board's colours (kinds and labels only).
        #[arg(long)]
        colour: Option<String>,
    },
    /// Removes one.
    Remove {
        /// Its id.
        name: String,
    },
}

/// One card change. Each writes a line in the card's thread.
#[derive(Debug, Subcommand)]
pub enum CardAction {
    /// Moves a card to a column, at a place in its order when given.
    Move {
        /// The card's key.
        card: String,
        /// The column's id; the card's own to reorder within it.
        column: String,
        /// Its place, counted from 0 at the top of the column's order.
        #[arg(long)]
        position: Option<usize>,
        /// Who moves it.
        #[arg(long, default_value = hylla_work::DEVELOPER)]
        author: String,
    },
    /// Pins a card to the top of its column.
    Pin {
        /// The card's key.
        card: String,
        /// Who pins it.
        #[arg(long, default_value = hylla_work::DEVELOPER)]
        author: String,
    },
    /// Unpins a card.
    Unpin {
        /// The card's key.
        card: String,
        /// Who unpins it.
        #[arg(long, default_value = hylla_work::DEVELOPER)]
        author: String,
    },
    /// Archives a card: off the board, nothing deleted.
    Archive {
        /// The card's key.
        card: String,
        /// Who archives it.
        #[arg(long, default_value = hylla_work::DEVELOPER)]
        author: String,
    },
    /// Restores an archived card to its column.
    Restore {
        /// The card's key.
        card: String,
        /// Who restores it.
        #[arg(long, default_value = hylla_work::DEVELOPER)]
        author: String,
    },
    /// Changes a card's title or text; the earlier text stays in its history.
    Edit {
        /// The card's key.
        card: String,
        /// The new title.
        #[arg(long)]
        title: Option<String>,
        /// The new text.
        #[arg(long)]
        body: Option<String>,
        /// Who edits it.
        #[arg(long, default_value = hylla_work::DEVELOPER)]
        author: String,
    },
    /// Sets a card's kind or colour.
    Style {
        /// The card's key.
        card: String,
        /// A declared card kind.
        #[arg(long, conflicts_with = "no_kind")]
        kind: Option<String>,
        /// Clears the kind.
        #[arg(long)]
        no_kind: bool,
        /// A colour the board offers.
        #[arg(long, conflicts_with = "no_colour")]
        colour: Option<String>,
        /// Clears the colour.
        #[arg(long)]
        no_colour: bool,
        /// Who sets it.
        #[arg(long, default_value = hylla_work::DEVELOPER)]
        author: String,
    },
    /// Every stored version of a card, oldest first.
    History {
        /// The card's key.
        card: String,
    },
}

/// What one `hylla board` call did.
#[derive(Debug, Serialize)]
pub struct BoardReport {
    /// The action run.
    pub action: String,
    /// One line a person reads.
    pub line: String,
    /// What the action returned.
    pub result: Value,
}

impl BoardReport {
    fn new(action: &str, line: impl Into<String>, result: Value) -> Self {
        Self {
            action: action.to_owned(),
            line: line.into(),
            result,
        }
    }
}

/// The stores one board call works on.
struct Stores {
    work: WorkGraph,
    settings: SettingsDb,
    limits: WorkLimits,
}

async fn stores(env: &common::HostEnv) -> anyhow::Result<Stores> {
    let cascade = common::build_cascade_with_settings(env).await?;
    let dirs = hylla_config::resolve_data_dirs(&cascade, None)
        .context("resolve hylla data directories")?;
    let settings = common::open_settings_db(env).await?;
    let path = dirs.work_db().path;
    if let Some(parent) = path.parent()
        && !parent.as_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("create parent directory for work db {path}"))?;
    }
    let work = WorkGraph::open(&dirs, &cascade)
        .await
        .with_context(|| format!("open work db at {path}"))?
        .with_author_ids(settings.clone());
    let limits = WorkLimits::resolve(&cascade).context("resolve the work.limits declaration")?;
    Ok(Stores {
        work,
        settings,
        limits,
    })
}

/// The card keyed `key`.
async fn card(work: &WorkGraph, key: &str) -> anyhow::Result<WorkNode> {
    let id = work
        .id_for(WorkNodeKind::Card, key)
        .with_context(|| format!("{key:?} is not a card key"))?;
    let node = work
        .node(&id)
        .await
        .with_context(|| format!("no card keyed {key:?}"))?;
    anyhow::ensure!(
        node.kind == WorkNodeKind::Card,
        "{key:?} names a {}, not a card",
        node.kind.as_str()
    );
    Ok(node)
}

/// Who makes the change, refused unless the name holds only
/// [`hylla_work::AUTHOR_NAME_CHARS`], so no look-alike name passes.
fn author(name: &str) -> anyhow::Result<Author> {
    Author::named(name).context("name who makes the change")
}

fn card_json(key: &str, card: &WorkNode) -> Value {
    json!({
        "card": key,
        "node_id": card.id.as_str(),
        "version": card.uuid.to_string(),
        "title": card.title,
        "column": card.column,
        "archived": card.archived,
        "pinned": card.pinned,
        "kind": card.card_kind,
        "colour": card.colour,
        "author": card.author.as_str(),
    })
}

fn column_json(c: &hylla_settings::BoardColumnDecl) -> Value {
    json!({
        "name": c.name,
        "label": c.label,
        "position": c.position,
        "needs_human": c.needs_human,
        "hidden": c.hidden,
        "private": c.private,
        "colour": c.colour,
    })
}

/// The registry `hylla board kind` or `hylla board label` changes.
fn tags(what: &str) -> BoardTags {
    if what == "kind" {
        BoardTags::CardKinds
    } else {
        BoardTags::EntryLabels
    }
}

/// Runs one `hylla board name` change through the core's removal, which holds every check.
async fn name_change(
    env: &common::HostEnv,
    settings: &SettingsDb,
    action: NameAction,
) -> anyhow::Result<BoardReport> {
    match action {
        NameAction::Remove { name, yes } => {
            anyhow::ensure!(
                yes,
                "taking {name} off the board cannot be undone; run `hylla board name remove \
                 {name} --yes`"
            );
            let sessions = common::root_dirs(env)?.board_sessions();
            let removed =
                hylla_settings::remove_board_name(settings, sessions.path.as_std_path(), &name)
                    .await?;
            let line = format!(
                "took {name} off the board: a new message to {name} is now refused, or stored \
                 with a note when Hylla cannot read who runs. What {name} \
                 wrote keeps its text."
            );
            Ok(BoardReport::new(
                "name-remove",
                line,
                json!({"name": removed.name, "id": removed.uuid}),
            ))
        }
    }
}

/// Lists who runs now through the core's read, and words its answer. The person reads every
/// field.
async fn agents_running(env: &common::HostEnv, s: &Stores) -> anyhow::Result<BoardReport> {
    let sessions = common::root_dirs(env)?.board_sessions();
    let sight = hylla_work::Sight::of(
        hylla_work::Reader::Person,
        &hylla_work::board_columns(&s.settings).await?,
    );
    let read = hylla_work::agents_running(
        &s.work,
        &s.settings,
        &sight,
        hylla_work::AgentsDetail::ALL,
        hylla_work::send_locks(Some(sessions.path.as_std_path())),
    )
    .await?;
    let mut lines: Vec<String> = read
        .running
        .iter()
        .map(|running| {
            let who = match &running.agent {
                Some(agent) => format!(
                    "{} ({}, {}, {})",
                    running.name,
                    agent.short_id,
                    agent.type_name,
                    agent.state.as_str()
                ),
                None => running.name.clone(),
            };
            match &running.work {
                Some(row) => format!(
                    "{who}: card {} {:?}{}{}{}",
                    row.card_key,
                    row.card_title,
                    row.duty
                        .as_ref()
                        .map(|duty| format!(" duty {duty}"))
                        .unwrap_or_default(),
                    row.state
                        .as_ref()
                        .map(|state| format!(", {state}"))
                        .unwrap_or_default(),
                    row.rank
                        .map(|rank| format!(", rank {rank}"))
                        .unwrap_or_default()
                ),
                None => format!("{who}: no current work"),
            }
        })
        .collect();
    if lines.is_empty() {
        lines.push(hylla_work::NOBODY_RUNNING.to_owned());
    }
    if read.unread.is_some() {
        lines.push(hylla_work::AGENTS_UNREAD_NOTE.to_owned());
    }
    lines.push(hylla_work::PINNED_NOT_LISTED.to_owned());
    let running: Vec<Value> = read
        .running
        .iter()
        .map(|running| {
            json!({
                "name": running.name,
                "agent": running.agent.as_ref().map(|agent| json!({
                    "short_id": agent.short_id,
                    "type_name": agent.type_name,
                    "state": agent.state.as_str(),
                    "terminal": agent.terminal,
                })),
                "work": running.work.as_ref().map(|row| json!({
                    "assignment_id": row.assignment.as_ref().map(hylla_model::NodeId::as_str),
                    "card_key": row.card_key,
                    "card_title": row.card_title,
                    "duty": row.duty,
                    "state": row.state,
                    "rank": row.rank,
                })),
            })
        })
        .collect();
    Ok(BoardReport::new(
        "agents",
        lines.join("\n"),
        json!({
            "running": running,
            "unread": read.unread.map(|_| hylla_work::AGENTS_UNREAD_NOTE),
            "queue_declared": read.queue_declared,
            "pinned": hylla_work::PINNED_NOT_LISTED,
            "withheld": read.detail.withheld(),
        }),
    ))
}

/// Runs one `hylla board` action.
///
/// # Errors
/// The refusal of the change, naming what the board declares, or a store
/// failure.
pub async fn run(env: &common::HostEnv, args: BoardArgs) -> anyhow::Result<BoardReport> {
    let s = stores(env).await?;
    let board = Board::new(&s.work, &s.settings);
    match args.action {
        BoardAction::PurgeArchived {
            keep_authors,
            keep_commenters,
            keep_file,
            dry_run,
            expected_selection,
            project,
        } => {
            let declared = std::fs::read_to_string(&keep_file)
                .with_context(|| format!("read preservation list {}", keep_file.display()))?;
            let keys = declared.lines().map(str::to_owned).collect();
            let declaration = s
                .settings
                .archive_purge_declaration()
                .await?
                .context("missing board.archive_purge declaration; nothing was deleted")?;
            let policy = hylla_work::ArchivePurgePolicy::new(keep_authors, keys)?
                .with_commenters(keep_commenters)?
                .with_declaration(declaration)
                .with_private_columns(hylla_work::board_columns(&s.settings).await?.private());
            let plan = s.work.plan_archive_purge(&policy).await?;
            if dry_run {
                let line = format!(
                    "{} archived cards to delete; {} cards kept; dry run, nothing changed",
                    plan.delete_keys.len(),
                    plan.kept.len()
                );
                return Ok(BoardReport::new(
                    "purge-archived",
                    line,
                    serde_json::to_value(plan)?,
                ));
            }
            anyhow::ensure!(
                expected_selection.as_deref() == Some(plan.selection_hash.as_str()),
                "reviewed selection is missing or changed; run dry-run again; nothing was deleted"
            );
            anyhow::ensure!(
                project.is_absolute(),
                "cleanup project must be absolute; nothing was deleted"
            );
            let project_name = project
                .to_str()
                .context("cleanup project must be UTF-8; nothing was deleted")?;
            hylla_work::new_file::declared_attachment_folders(&s.settings, project_name).await?;
            let closed = s.work.execute_archive_purge(&plan).await?;
            let cleanup = s
                .work
                .cleanup_purged_attachments(&s.settings, &project)
                .await;
            let cleanup = match cleanup {
                Ok(cleanup) => cleanup,
                Err(error) => {
                    return Ok(BoardReport::new(
                        "purge-archived",
                        format!(
                            "{} archived cards closed; cleanup failed: {error}; retry cleanup, not deletion{}",
                            closed.cards_closed,
                            closed
                                .journal_error
                                .as_ref()
                                .map(|error| format!("; {error}"))
                                .unwrap_or_default()
                        ),
                        json!({"plan": plan, "closed": closed, "cleanup_error": error.to_string()}),
                    ));
                }
            };
            let line = format!(
                "{} archived cards closed; {} files quarantined; {} files retained; {} original, left in place{}",
                closed.cards_closed,
                cleanup.quarantined.len(),
                cleanup.retained.len(),
                cleanup.originals.len(),
                closed
                    .journal_error
                    .as_ref()
                    .map(|error| format!("; {error}"))
                    .unwrap_or_default()
            );
            Ok(BoardReport::new(
                "purge-archived",
                line,
                json!({"plan": plan, "closed": closed, "cleanup": cleanup}),
            ))
        }
        BoardAction::Columns => {
            let columns = s.settings.vocab_column_list(None).await?.items;
            let tag_json = |list: Vec<hylla_settings::BoardTagDecl>| {
                list.into_iter()
                    .map(|t| json!({"name": t.name, "label": t.label, "colour": t.colour}))
                    .collect::<Vec<_>>()
            };
            let lane = s.settings.board_archived_lane().await?;
            let mut line = format!("{} column(s)", columns.len());
            for c in &columns {
                let mut flags = Vec::new();
                if c.hidden {
                    flags.push("hidden");
                }
                if c.private {
                    flags.push("private");
                }
                if c.needs_human {
                    flags.push("asks you");
                }
                line.push_str(&format!(
                    "\n  {}{}",
                    hylla_settings::shown_column(c),
                    if flags.is_empty() {
                        String::new()
                    } else {
                        format!(" [{}]", flags.join(", "))
                    }
                ));
            }
            line.push_str(&format!(
                "\n  Archived lane: {}",
                if lane.shown { "shown" } else { "hidden" }
            ));
            Ok(BoardReport::new(
                "columns",
                line,
                json!({
                    "columns": columns.iter().map(column_json).collect::<Vec<_>>(),
                    "card_kinds": tag_json(s.settings.board_tags(BoardTags::CardKinds).await?),
                    "entry_labels": tag_json(s.settings.board_tags(BoardTags::EntryLabels).await?),
                    "colours": s.settings.board_colours().await?.into_iter().map(|c| c.name).collect::<Vec<_>>(),
                    "archived_lane_shown": lane.shown,
                }),
            ))
        }
        BoardAction::Column { action } => column(&s, &board, action).await,
        BoardAction::Archived { shown } => {
            let lane = s.settings.board_archived_lane_set(shown == "show").await?;
            Ok(BoardReport::new(
                "archived",
                format!(
                    "the Archived lane is {}",
                    if lane.shown { "shown" } else { "hidden" }
                ),
                json!({"archived_lane_shown": lane.shown}),
            ))
        }
        BoardAction::Colour { action } => match action {
            TagAction::Set {
                name,
                label,
                colour,
            } => {
                anyhow::ensure!(
                    label.is_none() && colour.is_none(),
                    "a colour takes only its name"
                );
                let added = s.settings.board_colour_add(&name).await?;
                Ok(BoardReport::new(
                    "colour set",
                    format!("the board offers {}", added.name),
                    json!({"name": added.name, "position": added.position}),
                ))
            }
            TagAction::Remove { name } => {
                s.settings.board_colour_remove(&name).await?;
                Ok(BoardReport::new(
                    "colour remove",
                    format!("the board no longer offers {name}"),
                    json!({"name": name}),
                ))
            }
        },
        BoardAction::Kind { action } => tag(&s, "kind", action).await,
        BoardAction::Label { action } => tag(&s, "label", action).await,
        BoardAction::Card { action } => card_change(&s, &board, action).await,
        BoardAction::Name { action } => name_change(env, &s.settings, action).await,
        BoardAction::Agents => agents_running(env, &s).await,
        BoardAction::Order => {
            let order = board.order().await?;
            let mut line = String::new();
            let mut columns = serde_json::Map::new();
            for (column, cards) in &order.columns {
                let mut keys = Vec::new();
                for id in cards {
                    keys.push(s.work.key_of(id).await?);
                }
                line.push_str(&format!("{column}: {}\n", keys.join(", ")));
                columns.insert(column.clone(), json!(keys));
            }
            let mut archived = Vec::new();
            for id in &order.archived {
                archived.push(s.work.key_of(id).await?);
            }
            line.push_str(&format!("archived: {}", archived.join(", ")));
            Ok(BoardReport::new(
                "order",
                line,
                json!({"columns": columns, "archived": archived}),
            ))
        }
    }
}

async fn column(
    s: &Stores,
    board: &Board<'_>,
    action: ColumnAction,
) -> anyhow::Result<BoardReport> {
    let one = |action: &str, line: String, c: &hylla_settings::BoardColumnDecl| {
        BoardReport::new(action, line, column_json(c))
    };
    Ok(match action {
        ColumnAction::Add { name, label } => {
            let c = s.settings.board_column_add(&name, label.as_deref()).await?;
            one(
                "column add",
                format!("added {}", hylla_settings::shown_column(&c)),
                &c,
            )
        }
        ColumnAction::Rename { name, label } => {
            let c = s
                .settings
                .board_column_rename(&name, label.as_deref())
                .await?;
            one(
                "column rename",
                format!(
                    "{name} now shows as {}",
                    c.label.as_deref().unwrap_or(&name)
                ),
                &c,
            )
        }
        ColumnAction::Order { names } => {
            let columns = s.settings.board_column_reorder(&names).await?;
            BoardReport::new(
                "column order",
                format!(
                    "columns now: {}",
                    columns
                        .iter()
                        .map(|c| c.name.as_str())
                        .collect::<Vec<_>>()
                        .join(", ")
                ),
                json!(columns.iter().map(column_json).collect::<Vec<_>>()),
            )
        }
        ColumnAction::Hide { name } => {
            let c = s.settings.board_column_set_hidden(&name, true).await?;
            one("column hide", format!("{name} is hidden"), &c)
        }
        ColumnAction::Show { name } => {
            let c = s.settings.board_column_set_hidden(&name, false).await?;
            one("column show", format!("{name} is shown"), &c)
        }
        ColumnAction::Private { name, private } => {
            let c = s.settings.board_column_set_private(&name, private).await?;
            one(
                "column private",
                format!(
                    "{name} is {}",
                    if private {
                        "the person's alone"
                    } else {
                        "open to agents"
                    }
                ),
                &c,
            )
        }
        ColumnAction::Colour { name, colour } => {
            let c = s
                .settings
                .board_column_set_colour(&name, colour.as_deref())
                .await?;
            one(
                "column colour",
                format!("{name}: {}", colour.as_deref().unwrap_or("no colour")),
                &c,
            )
        }
        ColumnAction::Remove { name } => {
            board
                .remove_column(&name, &Author::new(hylla_work::DEVELOPER)?)
                .await?;
            BoardReport::new(
                "column remove",
                format!("removed {name}"),
                json!({"name": name}),
            )
        }
    })
}

async fn tag(s: &Stores, what: &str, action: TagAction) -> anyhow::Result<BoardReport> {
    Ok(match action {
        TagAction::Set {
            name,
            label,
            colour,
        } => {
            let t = s
                .settings
                .board_tag_declare(tags(what), &name, label.as_deref(), colour.as_deref())
                .await?;
            BoardReport::new(
                &format!("{what} set"),
                format!("{what} {} declared", t.name),
                json!({"name": t.name, "label": t.label, "colour": t.colour, "position": t.position}),
            )
        }
        TagAction::Remove { name } => {
            s.settings.board_tag_remove(tags(what), &name).await?;
            BoardReport::new(
                &format!("{what} remove"),
                format!("{what} {name} removed"),
                json!({"name": name}),
            )
        }
    })
}

async fn card_change(
    s: &Stores,
    board: &Board<'_>,
    action: CardAction,
) -> anyhow::Result<BoardReport> {
    let done = |action: &str, key: &str, line: String, after: &WorkNode| {
        BoardReport::new(action, line, card_json(key, after))
    };
    let archive_report =
        |action: &str, key: &str, mut line: String, outcome: &hylla_work::MoveOutcome| {
            let mut result = card_json(key, &outcome.card);
            if let Some(failed) = &outcome.queue_push_failed {
                result["queue_push_failed"] = json!(failed);
                line.push_str(&format!(
                    "; what it released was not pushed, so each agent it held waits for its \
                     next event: {failed}"
                ));
            }
            if let Some(warning) = &outcome.queue_warning {
                result["queue_warning"] = json!(warning);
                line.push_str(&format!(
                    "; the queue left this undone, and the change stands: {warning}"
                ));
            }
            BoardReport::new(action, line, result)
        };
    Ok(match action {
        CardAction::Move {
            card: key,
            column,
            position,
            author: by,
        } => {
            let read = card(&s.work, &key).await?;
            let outcome = board
                .place_outcome(&read, &author(&by)?, &column, position)
                .await?;
            let mut result = card_json(&key, &outcome.card);
            result["actor"] = json!(outcome.actor.as_str());
            result["changed"] = json!(outcome.changed);
            let mut line = if outcome.changed {
                format!("{key} is in {column}")
            } else {
                format!("{key} is unchanged in {column}")
            };
            if let Some(failed) = &outcome.queue_push_failed {
                result["queue_push_failed"] = json!(failed);
                line.push_str(&format!(
                    "; what it released was not pushed, so each agent it held waits for its \
                     next event: {failed}"
                ));
            }
            if let Some(warning) = &outcome.queue_warning {
                result["queue_warning"] = json!(warning);
                line.push_str(&format!(
                    "; the queue left this undone, and the move stands: {warning}"
                ));
            }
            BoardReport::new("card move", line, result)
        }
        CardAction::Pin {
            card: key,
            author: by,
        } => {
            let read = card(&s.work, &key).await?;
            let after = board.pin(&read, &author(&by)?, true).await?;
            done("card pin", &key, format!("{key} is pinned"), &after)
        }
        CardAction::Unpin {
            card: key,
            author: by,
        } => {
            let read = card(&s.work, &key).await?;
            let after = board.pin(&read, &author(&by)?, false).await?;
            done("card unpin", &key, format!("{key} is unpinned"), &after)
        }
        CardAction::Archive {
            card: key,
            author: by,
        } => {
            let read = card(&s.work, &key).await?;
            let outcome = board.archive_outcome(&read, &author(&by)?, true).await?;
            archive_report("card archive", &key, format!("{key} is archived"), &outcome)
        }
        CardAction::Restore {
            card: key,
            author: by,
        } => {
            let read = card(&s.work, &key).await?;
            let outcome = board.archive_outcome(&read, &author(&by)?, false).await?;
            archive_report("card restore", &key, format!("{key} is restored"), &outcome)
        }
        CardAction::Edit {
            card: key,
            title,
            body,
            author: by,
        } => {
            anyhow::ensure!(
                title.is_some() || body.is_some(),
                "give --title, --body or both"
            );
            let read = card(&s.work, &key).await?;
            let after = board
                .edit(&read, &author(&by)?, title, body, &s.limits)
                .await?;
            done("card edit", &key, format!("{key} is edited"), &after)
        }
        CardAction::Style {
            card: key,
            kind,
            no_kind,
            colour,
            no_colour,
            author: by,
        } => {
            let pick = |given: Option<String>, clear: bool| {
                if clear { Some(None) } else { given.map(Some) }
            };
            let read = card(&s.work, &key).await?;
            let after = board
                .style(
                    &read,
                    &author(&by)?,
                    pick(kind, no_kind),
                    pick(colour, no_colour),
                )
                .await?;
            done("card style", &key, format!("{key} is restyled"), &after)
        }
        CardAction::History { card: key } => {
            let read = card(&s.work, &key).await?;
            let versions = board.history(&read.id).await?;
            let rows: Vec<Value> = versions
                .iter()
                .map(|v| {
                    json!({
                        "version": v.node.uuid.to_string(),
                        "author": v.node.author.as_str(),
                        "title": v.node.title,
                        "body": v.node.body,
                        "column": v.node.column,
                        "archived": v.node.archived,
                        "pinned": v.node.pinned,
                        "kind": v.node.card_kind,
                        "colour": v.node.colour,
                        "written_seq": v.window.snapshot_start.band(),
                    })
                })
                .collect();
            BoardReport::new(
                "card history",
                format!("{key}: {} version(s)", rows.len()),
                json!({"card": key, "versions": rows}),
            )
        }
    })
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
    use hylla_work::{DeclaredColumns, NewCard};

    use super::*;

    #[tokio::test]
    async fn card_edit_refuses_author_system_from_the_command_line() {
        use crate::cmd::{Cli, Commands};
        use clap::Parser;

        let parsed = Cli::try_parse_from([
            "hylla", "board", "card", "edit", "note", "--title", "Edited", "--author", "system",
        ])
        .expect("parse");
        let Commands::Board(BoardArgs {
            action: BoardAction::Card { action },
        }) = parsed.command
        else {
            panic!("expected board card edit")
        };
        let dir = tempfile::tempdir().expect("fixture");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage"));
        cascade.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let s = Stores {
            work: WorkGraph::open_at(&path, &cascade).await.expect("work.db"),
            settings: SettingsDb::open_in_memory().await.expect("settings"),
            limits: WorkLimits::resolve(&cascade).expect("limits"),
        };
        let cols = DeclaredColumns::new(["backlog"]).expect("columns");
        s.work
            .create_card(
                NewCard {
                    key: "note".into(),
                    author: Author::new("system").expect("internal"),
                    title: "Note".into(),
                    column: "backlog".into(),
                    body: "text".into(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .expect("card");
        let before = s.work.high_water().await.expect("before");
        let err = card_change(&s, &Board::new(&s.work, &s.settings), action)
            .await
            .expect_err("reserved writer");
        assert!(
            format!("{err:#}").contains("Only Hylla can write as system"),
            "{err:#}"
        );
        assert_eq!(s.work.high_water().await.expect("after"), before);
    }

    /// Named limit: `hylla board card move` keeps the person's words whoever calls it, so
    /// a stale card names its row, its version and what the other writer did, a private
    /// column included. `--author` is a name the caller chooses, so it cannot tell an agent
    /// from the person, and a shell reader has `hylla board card history` anyway. This stands
    /// until the card cli-card-history-no-reader-2026-10-31 decides that route.
    ///
    /// The command takes no version: its one stale read is a write landing between its
    /// read and its move. So the stale card goes straight to the call the command makes,
    /// and the error goes out through the printer the command's errors use.
    #[tokio::test]
    async fn a_card_move_on_a_stale_version_names_the_row_and_the_private_column_limit() {
        let dir = tempfile::tempdir().expect("fixture");
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        let work = WorkGraph::open_at(&path, &cascade).await.expect("work.db");
        let settings = SettingsDb::open_in_memory().await.expect("settings");
        hylla_work::board_columns(&settings).await.expect("columns");
        settings
            .vocab_column_declare("secret", 99)
            .await
            .expect("column");
        settings
            .board_column_set_private("secret", true)
            .await
            .expect("private");
        let cols = DeclaredColumns::new(["backlog", "secret"]).expect("columns");
        let read = work
            .create_card(
                NewCard {
                    key: "held".into(),
                    author: author("rival").expect("name"),
                    title: "Held".into(),
                    column: "backlog".into(),
                    body: "body".into(),
                    to: Vec::new(),
                },
                &cols,
            )
            .await
            .expect("card");
        work.move_card(&read, author("rival").expect("name"), "secret", &cols)
            .await
            .expect("the other writer lands first");

        let err = Board::new(&work, &settings)
            .place_outcome(&read, &author("agent").expect("name"), "ready", None)
            .await
            .map(|_| ())
            .expect_err("the card differs from what was read");
        assert_eq!(
            crate::failure::Failure::from_error(&anyhow::Error::from(err)).message,
            format!(
                "work node {} is no longer at version {}: another writer moved it to secret first",
                read.id, read.uuid
            )
        );
    }
}
