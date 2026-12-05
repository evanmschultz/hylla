//! The pieces port: what the board declares, and what each queued piece may
//! send, decided exactly as board search decides what it embeds.

use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use async_trait::async_trait;
use futures::TryStreamExt;
use hylla_board_embed::{Declared, PieceNow, Pieces, PortError};
use hylla_model::{NodeId, Snapshot};
use hylla_settings::{SettingsChangeToken, SettingsDb};
use hylla_storage::StorageError;

use super::declaration::Declaration;
use crate::search::{MatchField, joined, text_piece};
use crate::settings_request::{DecisionsAhead, OpenRequests};
use crate::{BoardColumns, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind};

fn work(error: WorkError) -> PortError {
    PortError::new(format!("the board: {error}"))
}

fn lock<T>(mutex: &Mutex<T>) -> Result<std::sync::MutexGuard<'_, T>, PortError> {
    mutex
        .lock()
        .map_err(|_| PortError::new("the pieces lock was poisoned"))
}

/// Why `column` keeps a card's text from the model, if it does. A column
/// the board no longer declares is held: its privacy cannot be known.
fn holds(columns: &BoardColumns, column: &str) -> Option<&'static str> {
    if columns.is_private(column) {
        Some("private column")
    } else if columns.list().iter().any(|c| c.name == column) {
        None
    } else {
        Some("column not declared")
    }
}

/// The one rule for whether a card's column keeps the card's text, and the
/// text of every entry on it, from anyone but the person: the column the
/// card is stored in, or the one a decision not yet written moves it to,
/// as search shows it, is private or undeclared. A step's body is its
/// column, and no settings decision moves a step. A card with no column
/// that is no step has no column to call public. The worker's last read
/// before a send and the failed list both use it.
pub(crate) struct CardRule<'a> {
    pub(crate) graph: &'a WorkGraph,
    pub(crate) settings: &'a SettingsDb,
    /// The board's columns, read by the caller.
    pub(crate) columns: &'a BoardColumns,
}

impl CardRule<'_> {
    fn holds(&self, column: &str) -> Option<&'static str> {
        holds(self.columns, column)
    }

    /// The column a decision `settings.db` holds and the board does not yet
    /// will move `card` to, read as search reads it. `None` when no such
    /// decision is on `card`. With no open settings request on the board
    /// this is two reads: the write mark and the requests' ids. Otherwise
    /// five more read a view of the open requests: their rows, the edges out
    /// of them, which also name their cards, the cards of the questions among
    /// them with those cards' edges, and the answers to them. A decision on
    /// `card` adds three: its request's row, and its card's row and recipient
    /// removals. So 2, 7, then 10.
    async fn decided_column(
        &self,
        card: &NodeId,
        stored: &str,
    ) -> Result<Option<String>, WorkError> {
        let at = self.graph.high_water().await?;
        let pending: Vec<NodeId> = self
            .graph
            .storage
            .work_pending_request_ids(self.graph.scope.clone(), at)
            .try_collect()
            .await?;
        if pending.is_empty() {
            return Ok(None);
        }
        let head = self
            .graph
            .narrow_head(Vec::new(), pending.clone(), at)
            .await?;
        let open = OpenRequests::held_in(&head, pending);
        let cards = BTreeSet::from([card.clone()]);
        let ahead =
            DecisionsAhead::read_on_cards_in(self.graph, &head, self.settings, open, &cards)
                .await?;
        Ok(ahead
            .column_of(card, Some(stored))
            .filter(|decided| *decided != stored)
            .map(str::to_owned))
    }

    /// Why `card`'s column, stored or decided, keeps its text. A decision
    /// that cannot be read is an error, so nothing is let through.
    pub(crate) async fn column_holds(
        &self,
        card: &NodeId,
        stored: &str,
    ) -> Result<Option<String>, WorkError> {
        if let Some(reason) = self.holds(stored) {
            return Ok(Some(reason.to_owned()));
        }
        let Some(decided) = self.decided_column(card, stored).await? else {
            return Ok(None);
        };
        Ok(self
            .holds(&decided)
            .map(|reason| format!("decided into a {reason}")))
    }

    /// Whether a card with no column of its own is a run's step, by its
    /// outgoing `StepOf` edge: one edge read of that card's outgoing edges.
    async fn is_step(&self, card: &NodeId) -> Result<bool, WorkError> {
        Ok(self
            .graph
            .edges_from(card)
            .await?
            .iter()
            .any(|e| e.kind == WorkEdgeKind::StepOf))
    }

    /// Why `card`'s column keeps the text of the card and of every entry on
    /// it.
    pub(crate) async fn card_holds(&self, card: &WorkNode) -> Result<Option<String>, WorkError> {
        if let Some(column) = card.column.as_deref() {
            return self.column_holds(&card.id, column).await;
        }
        if !self.is_step(&card.id).await? {
            return Ok(Some("its card has no column".to_owned()));
        }
        Ok(self.holds(&card.body).map(str::to_owned))
    }
}

/// The card a thread entry hangs on, read whole. `None` when the entry
/// hangs on no card, or that card is gone.
pub(crate) async fn card_of(
    graph: &WorkGraph,
    entry: &NodeId,
) -> Result<Option<WorkNode>, WorkError> {
    let Some(card) = graph.entry_card(entry).await? else {
        return Ok(None);
    };
    match graph.node(&card).await {
        Ok(node) => Ok(Some(node)),
        Err(WorkError::Storage(StorageError::NodeNotFound { .. })) => Ok(None),
        Err(error) => Err(error),
    }
}

/// The marks the revision was last read at.
#[derive(Default)]
struct Seen {
    marks: Option<(SettingsChangeToken, Snapshot)>,
    revision: u64,
}

/// What the worker reads before it sends anything.
pub struct BoardPieces {
    graph: Arc<WorkGraph>,
    settings: SettingsDb,
    declaration: Declaration,
    seen: Mutex<Seen>,
    /// The generation [`Pieces::declared`] last called usable: the one the
    /// worker bound the model to for this turn. `None` when it said off or
    /// too wide, or before it was asked.
    turn: Mutex<Option<String>>,
}

impl BoardPieces {
    pub(crate) fn new(graph: Arc<WorkGraph>, declaration: Declaration) -> Self {
        Self {
            graph,
            settings: declaration.settings.clone(),
            declaration,
            seen: Mutex::new(Seen::default()),
            turn: Mutex::new(None),
        }
    }

    async fn declared_now(&self) -> Result<Declared, PortError> {
        let Some(current) = self.declaration.current().await? else {
            return Ok(Declared::Off);
        };
        let stored = self.graph.vector_index_width().await.map_err(work)?;
        Ok(match stored {
            // The host that applies the setting makes the index; this piece
            // never makes it, so nothing can be published yet.
            None => Declared::WidthDiffers {
                reason: format!(
                    "the board's vector index is not made yet; `models.{}` is {} wide",
                    current.algo, current.width
                ),
            },
            Some(stored) if stored != current.width => Declared::WidthDiffers {
                reason: format!(
                    "`models.{}` is {} wide, the board's vector index is {stored} wide",
                    current.algo, current.width
                ),
            },
            Some(_) => Declared::Usable {
                generation: current.generation,
            },
        })
    }

    /// Why the declaration now keeps text from the model, read fresh: board
    /// embedding is off, or the declared model is not the one this turn's
    /// model was bound to, so a send would go to a model no one declares.
    async fn declaration_holds(&self) -> Result<Option<String>, PortError> {
        let Some(current) = self.declaration.current().await? else {
            return Ok(Some("board embedding is off".to_owned()));
        };
        let turn = lock(&self.turn)?;
        Ok((turn.as_deref() != Some(current.generation.as_str()))
            .then(|| "the declared model changed".to_owned()))
    }

    /// The board's columns, read fresh for each piece.
    async fn columns(&self) -> Result<BoardColumns, PortError> {
        crate::board_columns(&self.settings)
            .await
            .map_err(|e| PortError::new(format!("the board columns: {e}")))
    }

    fn rule<'a>(&'a self, columns: &'a BoardColumns) -> CardRule<'a> {
        CardRule {
            graph: &self.graph,
            settings: &self.settings,
            columns,
        }
    }

    /// Whether `card`'s column, stored or decided, keeps its text from the
    /// model, by [`CardRule`].
    async fn column_holds(&self, card: &NodeId, stored: &str) -> Result<Option<String>, PortError> {
        let columns = self.columns().await?;
        self.rule(&columns)
            .column_holds(card, stored)
            .await
            .map_err(work)
    }

    /// Why the column of `card` keeps the text of an entry on it from the
    /// model, by [`CardRule`].
    async fn card_holds(&self, card: &WorkNode) -> Result<Option<String>, PortError> {
        let columns = self.columns().await?;
        self.rule(&columns).card_holds(card).await.map_err(work)
    }

    /// A thread entry's text, ruled by the column of the card it hangs on.
    /// An entry whose card is not found is held, not gone: no queue trigger
    /// watches the edge to its card, so a row dropped now never comes back.
    /// A comment while the switch for comments is off is parked, checked
    /// before the card's reads: only that setting releases it.
    async fn entry(&self, node: &WorkNode, field: MatchField) -> Result<Text, PortError> {
        if node.is_board_change() {
            return Ok(Text::Gone);
        }
        if field == MatchField::Comment && !self.declaration.embed_comments().await? {
            return Ok(Text::Parked("comments are not embedded".to_owned()));
        }
        let Some(card) = card_of(&self.graph, &node.id).await.map_err(work)? else {
            return Ok(Text::Held("its card is not found".to_owned()));
        };
        if let Some(reason) = self.card_holds(&card).await? {
            return Ok(Text::Held(reason));
        }
        Ok(match text_piece(0, field, node).embedded(true) {
            Some(text) => Text::Send(text.to_owned()),
            None => Text::Held("it has no text to embed".to_owned()),
        })
    }

    async fn text(&self, node: &WorkNode) -> Result<Text, PortError> {
        Ok(match node.kind {
            // A card with no column is a run's step: search embeds none.
            WorkNodeKind::Card => match node.column.as_deref() {
                None => Text::Gone,
                Some(column) => match self.column_holds(&node.id, column).await? {
                    Some(reason) => Text::Held(reason),
                    None => Text::Send(joined(node.title.as_deref(), &node.body)),
                },
            },
            WorkNodeKind::Comment => self.entry(node, MatchField::Comment).await?,
            WorkNodeKind::Question => self.entry(node, MatchField::Question).await?,
            WorkNodeKind::Answer => self.entry(node, MatchField::Answer).await?,
            WorkNodeKind::Outcome => self.entry(node, MatchField::Outcome).await?,
            // Files, drafts and every other kind carry no text search embeds.
            _ => Text::Gone,
        })
    }
}

/// What one piece may send.
enum Text {
    /// Its queue row goes: what the queue's triggers own, a non-text kind
    /// or a card search embeds none of.
    Gone,
    Held(String),
    Parked(String),
    Send(String),
}

#[async_trait]
impl Pieces for BoardPieces {
    /// Keeps the generation it calls usable, which the worker binds the
    /// model to, so [`Pieces::read`] can hold text a later declaration would
    /// send elsewhere. A failed read keeps none.
    async fn declared(&self) -> Result<Declared, PortError> {
        *lock(&self.turn)? = None;
        let declared = self.declared_now().await?;
        if let Declared::Usable { generation } = &declared {
            *lock(&self.turn)? = Some(generation.clone());
        }
        Ok(declared)
    }

    /// Moves when settings change (a column turned private, a switch turned
    /// off, another model declared, a settings decision recorded) or when
    /// the board is written (a card moved into a private column). It may
    /// move when nothing relevant changed; it never stays still when
    /// something did.
    async fn revision(&self) -> Result<u64, PortError> {
        let token = self
            .settings
            .change_token()
            .await
            .map_err(|e| PortError::new(format!("the settings change token: {e}")))?;
        let mark = self.graph.high_water().await.map_err(work)?;
        let mut seen = lock(&self.seen)?;
        if seen.marks != Some((token, mark)) {
            seen.marks = Some((token, mark));
            seen.revision += 1;
        }
        Ok(seen.revision)
    }

    async fn still_allowed(&self, revision: u64, generation: &str) -> Result<bool, PortError> {
        let Some(current) = self.declaration.current().await? else {
            return Ok(false);
        };
        Ok(current.generation == generation && self.revision().await? == revision)
    }

    /// The last read before text leaves the machine, so it fails closed.
    /// A gone piece is gone first, never held; a run's step card is gone, as
    /// search embeds none. Then text is held when its card's stored column,
    /// or the column a decision not yet written moves that card to, is
    /// private or undeclared. An entry on a run's step is held when the
    /// step's body, its column, is private or undeclared; an entry on a
    /// card with no column that is no step is held, and so is an entry
    /// whose card is not found. A comment is parked while the switch for
    /// comments is off. Text is also held when board embedding is off, or
    /// when the declared model is not the one this turn bound. A decision
    /// that cannot be read is an error, and the worker then sends nothing.
    async fn read(
        &self,
        node_id: &NodeId,
        snapshot_start: Snapshot,
    ) -> Result<PieceNow, PortError> {
        let row = match self
            .graph
            .storage
            .get_node(&self.graph.scope, node_id)
            .await
        {
            Ok(row) => row,
            Err(StorageError::NodeNotFound { .. }) => return Ok(PieceNow::Gone),
            Err(error) => return Err(work(WorkError::Storage(error))),
        };
        if row.version.snapshot_start != snapshot_start {
            return Ok(PieceNow::Gone);
        }
        let node = crate::decode(&row).map_err(work)?;
        Ok(match self.text(&node).await? {
            Text::Gone => PieceNow::Gone,
            Text::Held(reason) => PieceNow::Held { reason },
            Text::Parked(reason) => PieceNow::Parked { reason },
            Text::Send(text) => match self.declaration_holds().await? {
                Some(reason) => PieceNow::Held { reason },
                None => PieceNow::Allowed {
                    text,
                    fingerprint: row.core.content_fingerprint(),
                },
            },
        })
    }

    /// Comments are the only parked pieces; the switch that parks them is
    /// read fresh.
    async fn parked_lifted(&self) -> Result<bool, PortError> {
        self.declaration.embed_comments().await
    }
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML, WORK_LIMITS_DEFAULTS_TOML};
    use hylla_settings::{SettingsDb, SettingsDecision};

    use super::CardRule;
    use crate::{
        AskedChange, Author, DeclaredColumns, NewCard, NewQuestion, SettingsApproval, WorkGraph,
        WorkLimits, WorkNode,
    };

    struct World {
        _dir: tempfile::TempDir,
        work: WorkGraph,
        settings: SettingsDb,
        limits: WorkLimits,
    }

    async fn world() -> World {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("storage definition"));
        cascade.push(Layer::defaults(WORK_LIMITS_DEFAULTS_TOML).expect("limits definition"));
        let dir = tempfile::tempdir().expect("tempdir");
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8 path");
        let work = WorkGraph::open_at(&path, &cascade)
            .await
            .expect("open work graph");
        let settings = SettingsDb::open(
            Utf8PathBuf::from_path_buf(dir.path().join("settings.db")).expect("utf8 path"),
        )
        .await
        .expect("open settings");
        let limits = WorkLimits::resolve(&cascade).expect("limits");
        World {
            _dir: dir,
            work,
            settings,
            limits,
        }
    }

    fn who() -> Author {
        Author::new("orch").expect("author")
    }

    async fn card(w: &World, key: &str) -> WorkNode {
        w.work
            .create_card(
                NewCard {
                    key: format!("card-{key}"),
                    author: who(),
                    title: key.to_owned(),
                    column: "waiting".to_owned(),
                    body: "a card".to_owned(),
                    to: Vec::new(),
                },
                &DeclaredColumns::new(["waiting"]).expect("columns"),
            )
            .await
            .expect("card")
    }

    /// A settings request on `card`, asking to set `probe.<key>`.
    async fn ask(w: &World, card: &WorkNode, key: &str) -> WorkNode {
        let copy = w.settings.scratch_copy().await.expect("copy");
        copy.db()
            .setting_set(&format!("probe.{key}"), &serde_json::json!(true))
            .await
            .expect("write the copy");
        let changes = copy.changes().await.expect("compare");
        w.work
            .ask_settings(
                &card.id,
                NewQuestion {
                    key: key.to_owned(),
                    author: who(),
                    title: "Approve changing Probe?".to_owned(),
                    body: "One setting.".to_owned(),
                    refs: Vec::new(),
                    to: Vec::new(),
                    terminal: None,
                },
                AskedChange {
                    reason: None,
                    calls: Vec::new(),
                    changes,
                },
                &w.limits,
            )
            .await
            .expect("ask")
    }

    /// Records `settings.db`'s Approve of `question` and nothing on the board.
    async fn approve(w: &World, question: &WorkNode) {
        let Some(SettingsApproval::Request { changes, .. }) = &question.settings_approval else {
            panic!("not a request");
        };
        w.settings
            .settings_request_decide(question.id.as_str(), SettingsDecision::Approve, changes)
            .await
            .expect("record only");
    }

    /// What [`CardRule::decided_column`] finds for `card`, stored in
    /// `waiting`, and the `work.db` reads it makes.
    async fn decided_reads(w: &World, card: &WorkNode) -> (Option<String>, usize) {
        let columns = crate::board_columns(&w.settings).await.expect("columns");
        let rule = CardRule {
            graph: &w.work,
            settings: &w.settings,
            columns: &columns,
        };
        w.work.observe_reads(true).expect("reader observer");
        let found = rule
            .decided_column(&card.id, "waiting")
            .await
            .expect("decided column");
        let reads = w.work.observe_reads(false).expect("reader observer").len();
        (found, reads)
    }

    /// The column a decision sends a card to reads the open requests' ids
    /// once, however the request on the card stands: none open on the board,
    /// one open on another card, one open on this card with no decision, and
    /// that one decided.
    #[tokio::test]
    async fn the_decided_column_reads_the_open_request_ids_once() {
        let w = world().await;
        let asked = card(&w, "asked").await;
        let none_open = decided_reads(&w, &asked).await;
        let other = card(&w, "other").await;
        ask(&w, &other, "elsewhere").await;
        let open_elsewhere = decided_reads(&w, &asked).await;
        let question = ask(&w, &asked, "here").await;
        let open_here = decided_reads(&w, &asked).await;
        approve(&w, &question).await;
        let decided = decided_reads(&w, &asked).await;
        let done = crate::settings_request::decided_column(&w.settings)
            .await
            .expect("declared");
        let seen = [none_open, open_elsewhere, open_here, decided];
        eprintln!("DECIDED_COLUMN_READS {seen:?}");
        assert_eq!(
            seen.iter()
                .map(|(found, _)| found.clone())
                .collect::<Vec<_>>(),
            vec![None, None, None, Some(done)],
            "only the decision on the card moves it"
        );
        assert_eq!(
            seen.iter().map(|(_, reads)| *reads).collect::<Vec<_>>(),
            vec![2, 7, 7, 10],
            "what each read costs: {seen:?}"
        );
    }
}
