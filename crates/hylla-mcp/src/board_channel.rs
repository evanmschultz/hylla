//! Pushes board answers into the Claude Code session that asked, over the
//! Claude Code channel extension (`notifications/claude/channel`).
//!
//! Answers are written by ANOTHER process — the desktop app, or the phone
//! through it — so this serve cannot see them happen; it polls `work.db` at the
//! declared interval and reads the board only when the head moved.
//!
//! Events cover what was written after this serve started. A durable
//! "delivered" marker would be a lie: Claude Code acknowledges nothing, and
//! drops every event from a server it did not load as a channel. The board is
//! the record; an event only says "look now".

use std::collections::{BTreeMap, HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

use futures::TryStreamExt;
use hylla_model::{Edge, EdgeQuery, Node, NodeId, NodeQuery};
use hylla_storage::GraphHead;
use hylla_work::{Author, WorkEdgeKind, WorkError, WorkGraph, WorkNode, WorkNodeKind};
use rmcp::model::{CustomNotification, ServerNotification};
use rmcp::service::{Peer, RoleServer, ServiceError};

/// Experimental capability key Claude Code registers a channel listener for.
pub const CHANNEL_CAPABILITY: &str = "claude/channel";
/// Notification method Claude Code reads a channel event from.
pub const CHANNEL_METHOD: &str = "notifications/claude/channel";

/// What this serve watches and how often.
#[derive(Debug, Clone)]
pub struct BoardChannel {
    poll_interval: Duration,
    author: Author,
    card: Option<String>,
}

impl BoardChannel {
    /// Watches questions `author` asked — on `card` only, when the serve is
    /// pinned to one.
    #[must_use]
    pub fn new(poll_interval: Duration, author: Author, card: Option<String>) -> Self {
        Self {
            poll_interval,
            author,
            card,
        }
    }

    /// How to read the rest of a card's thread: a pinned serve reads only its
    /// own card, and a policy may keep the orchestrator's board read without
    /// its card read.
    fn read_hint(&self) -> &'static str {
        if self.card.is_some() {
            "hylla_card_get"
        } else {
            "hylla_card_get with the event's card_id, or hylla_board_get with card_ids"
        }
    }

    /// What Claude is told about the events when the server connects.
    pub(crate) fn instructions(&self) -> String {
        format!(
            "Board events arrive as <channel kind=\"answer|follow_up\" card_id=… question_id=…>.\n\
             Each one is a reply to a question you asked, carried in full.\n\
             Read the rest of the card's thread with {}.",
            self.read_hint()
        )
    }
}

/// A board-channel failure. Every one ends the serve: a watcher that stopped
/// quietly would leave the session waiting on answers that never arrive.
#[derive(Debug, thiserror::Error)]
pub enum BoardChannelError {
    /// Reading `work.db` failed.
    #[error("board channel could not read work.db: {0}")]
    Work(#[from] WorkError),
    /// The notification could not be written to the client.
    #[error("board channel could not send an event: {0}")]
    Send(#[source] ServiceError),
    /// The channel is on but this serve holds no work graph to watch.
    #[error("board channel is on, but this serve has no work.db to watch")]
    NoWorkGraph,
}

/// One event, ready to send.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChannelEvent {
    /// Orders a scan's events so a reader sees them in a stable sequence.
    order: String,
    content: String,
    meta: BTreeMap<&'static str, String>,
}

impl ChannelEvent {
    fn notification(&self) -> ServerNotification {
        ServerNotification::CustomNotification(CustomNotification::new(
            CHANNEL_METHOD,
            Some(serde_json::json!({ "content": self.content, "meta": self.meta })),
        ))
    }
}

/// The board as one scan reads it.
struct Board {
    questions: HashMap<NodeId, WorkNode>,
    answers: HashMap<NodeId, WorkNode>,
    card_keys: HashMap<NodeId, String>,
    /// question -> card it sits on.
    on_card: HashMap<NodeId, NodeId>,
    /// answer -> question it answers.
    answers_to: HashMap<NodeId, NodeId>,
    /// question -> questions it follows up.
    follows_up: HashMap<NodeId, Vec<NodeId>>,
}

impl Board {
    async fn read(work: &WorkGraph) -> Result<Self, WorkError> {
        let by_id = |nodes: Vec<WorkNode>| {
            nodes
                .into_iter()
                .map(|n| (n.id.clone(), n))
                .collect::<HashMap<_, _>>()
        };
        let questions = by_id(work.nodes_of(WorkNodeKind::Question).await?);
        let answers = by_id(work.nodes_of(WorkNodeKind::Answer).await?);
        // The key is the row's name; the decoded node does not carry it.
        let cards: Vec<Node> = work
            .storage()
            .nodes(NodeQuery {
                kinds: vec![WorkNodeKind::Card.as_str().into()],
                ..NodeQuery::default()
            })
            .try_collect()
            .await?;
        let card_keys = cards
            .into_iter()
            .map(|n| (n.core.id, n.core.name.to_string()))
            .collect();
        let edges: Vec<Edge> = work
            .storage()
            .edges(EdgeQuery::default())
            .try_collect()
            .await?;
        let mut on_card = HashMap::new();
        let mut answers_to = HashMap::new();
        let mut follows_up: HashMap<NodeId, Vec<NodeId>> = HashMap::new();
        for edge in edges {
            let relation = edge.relation_kind.as_deref();
            if relation == Some(WorkEdgeKind::On.as_str()) && questions.contains_key(&edge.from) {
                on_card.insert(edge.from, edge.to);
            } else if relation == Some(WorkEdgeKind::Answers.as_str()) {
                answers_to.insert(edge.from, edge.to);
            } else if relation == Some(WorkEdgeKind::CausedBy.as_str())
                && questions.contains_key(&edge.from)
                && questions.contains_key(&edge.to)
            {
                follows_up.entry(edge.from).or_default().push(edge.to);
            }
        }
        Ok(Self {
            questions,
            answers,
            card_keys,
            on_card,
            answers_to,
            follows_up,
        })
    }

    fn ids(&self) -> impl Iterator<Item = &NodeId> {
        self.questions.keys().chain(self.answers.keys())
    }

    /// The card key `question` sits on, when this channel watches it.
    fn watched_card(&self, channel: &BoardChannel, question: &NodeId) -> Option<&str> {
        let asked = self.questions.get(question)?;
        if asked.author != channel.author {
            return None;
        }
        let card = self.card_keys.get(self.on_card.get(question)?)?;
        match &channel.card {
            Some(pinned) if pinned != card => None,
            _ => Some(card),
        }
    }

    /// Events for every answer and follow-up absent from `seen`.
    fn events(&self, channel: &BoardChannel, seen: &HashSet<NodeId>) -> Vec<ChannelEvent> {
        let mut events = Vec::new();
        for (id, answer) in &self.answers {
            if seen.contains(id) {
                continue;
            }
            let Some(question_id) = self.answers_to.get(id) else {
                continue;
            };
            let Some(card) = self.watched_card(channel, question_id) else {
                continue;
            };
            let question = &self.questions[question_id];
            events.push(ChannelEvent {
                order: id.to_string(),
                content: format!(
                    "{} answered: {}\n{}",
                    answer.author.as_str(),
                    headline(question),
                    answer.body.trim()
                ),
                meta: BTreeMap::from([
                    ("kind", "answer".to_owned()),
                    ("card_id", card.to_owned()),
                    ("question_id", question_id.to_string()),
                    ("answer_id", id.to_string()),
                ]),
            });
        }
        for (id, follow_up) in &self.questions {
            if seen.contains(id) || follow_up.author == channel.author {
                continue;
            }
            let Some(original) = self.follows_up.get(id).and_then(|targets| {
                targets
                    .iter()
                    .find(|q| self.watched_card(channel, q).is_some())
            }) else {
                continue;
            };
            let card = self.watched_card(channel, original).unwrap_or_default();
            events.push(ChannelEvent {
                order: id.to_string(),
                content: format!(
                    "{} asked a follow-up on: {}\n{}",
                    follow_up.author.as_str(),
                    headline(&self.questions[original]),
                    whole(follow_up)
                ),
                meta: BTreeMap::from([
                    ("kind", "follow_up".to_owned()),
                    ("card_id", card.to_owned()),
                    ("question_id", original.to_string()),
                    ("follow_up_id", id.to_string()),
                ]),
            });
        }
        events.sort_by(|a, b| a.order.cmp(&b.order));
        events
    }
}

/// A question's one line: its title, else the first line of its body.
fn headline(question: &WorkNode) -> String {
    question
        .title
        .clone()
        .unwrap_or_else(|| question.body.lines().next().unwrap_or_default().to_owned())
}

/// A question in full: its title, when it has one, over its whole body.
fn whole(question: &WorkNode) -> String {
    let body = question.body.trim();
    match question.title.as_deref().map(str::trim) {
        Some(title) if !title.is_empty() && title != body => format!("{title}\n{body}"),
        _ => body.to_owned(),
    }
}

/// Watches `work.db` for answers written after it started.
pub(crate) struct Watcher {
    channel: BoardChannel,
    work: Arc<WorkGraph>,
    head: GraphHead,
    seen: HashSet<NodeId>,
}

impl Watcher {
    /// Everything on the board NOW counts as seen. The head is read BEFORE the
    /// board, so any write after that read moves the head the first poll sees.
    pub(crate) async fn start(
        channel: BoardChannel,
        work: Arc<WorkGraph>,
    ) -> Result<Self, BoardChannelError> {
        let head = work
            .storage()
            .graph_head(None)
            .await
            .map_err(WorkError::from)?;
        let board = Board::read(&work).await?;
        let seen = board.ids().cloned().collect();
        Ok(Self {
            channel,
            work,
            head,
            seen,
        })
    }

    /// Events since the last poll; the board is read only when the head moved.
    pub(crate) async fn poll(&mut self) -> Result<Vec<ChannelEvent>, BoardChannelError> {
        let head = self
            .work
            .storage()
            .graph_head(None)
            .await
            .map_err(WorkError::from)?;
        if head == self.head {
            return Ok(Vec::new());
        }
        self.head = head;
        let board = Board::read(&self.work).await?;
        let events = board.events(&self.channel, &self.seen);
        self.seen.extend(board.ids().cloned());
        Ok(events)
    }

    /// Polls until the client goes away. A closed transport is the client
    /// leaving, which ends the serve on its own; every other failure is loud.
    pub(crate) async fn run(mut self, peer: Peer<RoleServer>) -> Result<(), BoardChannelError> {
        loop {
            tokio::time::sleep(self.channel.poll_interval).await;
            for event in self.poll().await? {
                match peer.send_notification(event.notification()).await {
                    Ok(()) => {}
                    Err(ServiceError::TransportClosed) => return Ok(()),
                    Err(other) => return Err(BoardChannelError::Send(other)),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use camino::Utf8PathBuf;
    use hylla_config::{Cascade, Layer, STORAGE_WRITE_DEFAULTS_TOML};
    use hylla_work::{DeclaredColumns, NewCard, NewWorkNode};

    use super::*;

    fn author(name: &str) -> Author {
        Author::new(name).expect("author")
    }

    async fn work(dir: &tempfile::TempDir) -> Arc<WorkGraph> {
        let mut cascade = Cascade::new();
        cascade.push(Layer::defaults(STORAGE_WRITE_DEFAULTS_TOML).expect("definition"));
        let path = Utf8PathBuf::from_path_buf(dir.path().join("work.db")).expect("utf8");
        Arc::new(WorkGraph::open_at(&path, &cascade).await.expect("open"))
    }

    async fn card(work: &WorkGraph, key: &str) -> WorkNode {
        let columns = DeclaredColumns::new(["todo"]).expect("columns");
        work.create_card(
            NewCard {
                key: key.to_owned(),
                author: author("orchestrator"),
                title: key.to_owned(),
                column: "todo".to_owned(),
                body: String::new(),
            },
            &columns,
        )
        .await
        .expect("card")
    }

    async fn ask(work: &WorkGraph, card: &WorkNode, key: &str, by: &str, body: &str) -> WorkNode {
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: key.to_owned(),
                author: author(by),
                body: body.to_owned(),
            },
            &[(WorkEdgeKind::On, card.id.clone())],
        )
        .await
        .expect("question")
    }

    fn channel(card: Option<&str>) -> BoardChannel {
        BoardChannel::new(
            Duration::from_millis(1),
            author("orchestrator"),
            card.map(str::to_owned),
        )
    }

    #[tokio::test]
    async fn only_answers_to_watched_questions_written_after_start_become_events() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let board_card = card(&work, "c1").await;
        let other_card = card(&work, "c2").await;
        let old = ask(&work, &board_card, "q-old", "orchestrator", "old?").await;
        work.answer(&old, author("evan"), "before start")
            .await
            .expect("answer");
        let mine = ask(&work, &board_card, "q-mine", "orchestrator", "mine?\nmore").await;
        let theirs = ask(&work, &board_card, "q-theirs", "someone", "theirs?").await;
        let elsewhere = ask(&work, &other_card, "q-else", "orchestrator", "else?").await;

        let mut watcher = Watcher::start(channel(Some("c1")), Arc::clone(&work))
            .await
            .expect("start");
        assert!(
            watcher.poll().await.expect("poll").is_empty(),
            "nothing new"
        );

        let answer = work
            .answer(&mine, author("evan"), "yes\nbecause")
            .await
            .expect("answer");
        work.answer(&theirs, author("evan"), "no")
            .await
            .expect("answer");
        work.answer(&elsewhere, author("evan"), "no")
            .await
            .expect("answer");

        let events = watcher.poll().await.expect("poll");
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].content, "evan answered: mine?\nyes\nbecause");
        assert_eq!(events[0].meta["card_id"], "c1");
        assert_eq!(events[0].meta["question_id"], mine.id.to_string());
        assert_eq!(events[0].meta["answer_id"], answer.id.to_string());
        assert!(watcher.poll().await.expect("poll").is_empty(), "no repeat");
    }

    /// A card that entered a column needing the developer asks as its author,
    /// so his answer reaches the asker as the same answer event any question's
    /// does.
    #[tokio::test]
    async fn an_answer_to_a_cards_own_question_is_an_answer_event() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let board_card = card(&work, "c1").await;
        let limits = hylla_work::WorkLimits::resolve(&{
            let mut c = Cascade::new();
            c.push(Layer::defaults(hylla_config::WORK_LIMITS_DEFAULTS_TOML).expect("limits"));
            c
        })
        .expect("limits");
        let asked = work
            .ask_about_card(&board_card, author("orchestrator"), &limits)
            .await
            .expect("the card asks");
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work))
            .await
            .expect("start");

        let answer = work
            .answer(&asked, author("evan"), "go")
            .await
            .expect("answer");

        let events = watcher.poll().await.expect("poll");
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(events[0].meta["kind"], "answer");
        assert_eq!(events[0].meta["card_id"], "c1");
        assert_eq!(events[0].meta["question_id"], asked.id.to_string());
        assert_eq!(events[0].meta["answer_id"], answer.id.to_string());
        assert_eq!(events[0].content, "evan answered: c1\ngo");
    }

    #[tokio::test]
    async fn a_follow_up_from_someone_else_is_an_event() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let board_card = card(&work, "c1").await;
        let mine = ask(&work, &board_card, "q-mine", "orchestrator", "mine?").await;
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work))
            .await
            .expect("start");

        let follow_up = work
            .create(
                NewWorkNode {
                    kind: WorkNodeKind::Question,
                    key: "q-follow".to_owned(),
                    author: author("evan"),
                    body: "which one?".to_owned(),
                },
                &[
                    (WorkEdgeKind::On, board_card.id.clone()),
                    (WorkEdgeKind::CausedBy, mine.id.clone()),
                ],
            )
            .await
            .expect("follow-up");

        let events = watcher.poll().await.expect("poll");
        assert_eq!(events.len(), 1, "{events:?}");
        assert_eq!(
            events[0].content,
            "evan asked a follow-up on: mine?\nwhich one?"
        );
        assert_eq!(events[0].meta["kind"], "follow_up");
        assert_eq!(events[0].meta["follow_up_id"], follow_up.id.to_string());
    }

    /// The event carries the reply whole, every line of it, so the session
    /// acts on it without reading the board.
    #[tokio::test]
    async fn an_answer_and_a_follow_up_arrive_whole() {
        let dir = tempfile::tempdir().expect("tempdir");
        let work = work(&dir).await;
        let board_card = card(&work, "c1").await;
        let mine = ask(&work, &board_card, "q-mine", "orchestrator", "which?").await;
        let other = ask(&work, &board_card, "q-other", "orchestrator", "and?").await;
        let mut watcher = Watcher::start(channel(None), Arc::clone(&work))
            .await
            .expect("start");

        let long = "Go with the second.\n\nWhy:\n- it keeps the pin\n- it is smaller\n\nThen push.";
        work.answer(&mine, author("evan"), long)
            .await
            .expect("answer");
        let follow_up = format!("{}\n\nthe red one, or the blue one?", "x".repeat(400));
        work.create(
            NewWorkNode {
                kind: WorkNodeKind::Question,
                key: "q-follow".to_owned(),
                author: author("evan"),
                body: follow_up.clone(),
            },
            &[
                (WorkEdgeKind::On, board_card.id.clone()),
                (WorkEdgeKind::CausedBy, other.id.clone()),
            ],
        )
        .await
        .expect("follow-up");

        let events = watcher.poll().await.expect("poll");
        let content = |kind: &str| {
            events
                .iter()
                .find(|e| e.meta["kind"] == kind)
                .unwrap_or_else(|| panic!("{kind}: {events:?}"))
                .content
                .clone()
        };
        assert_eq!(content("answer"), format!("evan answered: which?\n{long}"));
        assert_eq!(
            content("follow_up"),
            format!("evan asked a follow-up on: and?\n{follow_up}")
        );
        assert!(
            events.iter().all(|e| !e.content.contains("more in")),
            "{events:?}"
        );
    }
}
