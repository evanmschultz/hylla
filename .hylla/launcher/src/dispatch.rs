//! Starts the agents the board's queue is waiting on. One read of `hylla_board_holes` and
//! `hylla_board_queue` finds each duty, on a card in an eligible column, whose assignee has no
//! live session (`gone`) or has not taken it (`not_started`). Each one either starts its agent on
//! the card, is skipped with the reason said, or gets a comment to orch naming what is missing.
//! Nothing is passed over in silence.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::time::{Duration, Instant};

use camino::Utf8Path;
use serde::Deserialize;
use serde_json::{Value, json};

use crate::board::{Session, structured};
use crate::error::{BoardError, LaunchError, MintError};
use crate::gate::{self, MintRequest};
use crate::home::Place;
use crate::record::{AgentRecord, RECORD_FILE, read_json};
use crate::session::live_pid;

/// The ceiling dispatch's own session is minted from: the only one holding the queue reads.
pub const DISPATCH_CEILING: &str = "orchestrator";
/// Who dispatch's comments go to.
pub const RECIPIENT: &str = "orch";
const HOLES_TOOL: &str = "hylla_board_holes";
const QUEUE_TOOL: &str = "hylla_board_queue";
const COMMENT_TOOL: &str = "hylla_card_comment";
/// How long dispatch's mint may take, its probe of the board included.
const MINT_TIMEOUT: Duration = Duration::from_secs(60);

#[derive(Debug, thiserror::Error)]
pub enum DispatchError {
    #[error(transparent)]
    Mint(#[from] MintError),
    #[error(transparent)]
    Board(#[from] BoardError),
    #[error(transparent)]
    Launch(#[from] LaunchError),
    #[error("{tool} answered in a shape dispatch cannot read: {why}")]
    Reply { tool: &'static str, why: String },
}

#[derive(Debug, Deserialize)]
struct Holes {
    rows: Vec<HoleRow>,
    #[serde(default)]
    unknown_evidence: Vec<UnknownRow>,
}

#[derive(Debug, Deserialize)]
struct HoleRow {
    state: String,
    card_id: String,
    #[serde(default)]
    assignment_id: Option<String>,
    #[serde(default)]
    assignee: Option<String>,
}

#[derive(Debug, Deserialize)]
struct UnknownRow {
    assignment_id: String,
    observation: String,
}

#[derive(Debug, Deserialize)]
struct QueuePage {
    rows: Vec<QueueRow>,
    truncated: bool,
    #[serde(default)]
    next_cursor: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
pub struct QueueRow {
    pub assignment_id: String,
    pub card_id: String,
    pub card_on_board: bool,
    #[serde(default)]
    pub assignee: Option<String>,
    #[serde(default)]
    pub rank: Option<u32>,
}

/// One duty the board says is owed a session.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Owed {
    pub card: String,
    pub assignment_id: String,
    pub assignee: Option<String>,
    /// `gone`: the board reads the assignee's name as free. Otherwise only `not_started`.
    pub gone: bool,
    /// The board could not read whether the name is held.
    pub holder_unknown: bool,
    pub on_board: Option<bool>,
    pub rank: Option<u32>,
}

/// Every `gone` or `not_started` row, one per assignment, joined to its queue row, in queue
/// order: rank first, unranked last, then card and assignment.
pub fn owed(holes: &Value, queue: &[QueueRow]) -> Result<Vec<Owed>, DispatchError> {
    let holes: Holes = serde_json::from_value(holes.clone()).map_err(|e| DispatchError::Reply {
        tool: HOLES_TOOL,
        why: e.to_string(),
    })?;
    let unknown: BTreeSet<&str> = holes
        .unknown_evidence
        .iter()
        .filter(|u| u.observation == "holder")
        .map(|u| u.assignment_id.as_str())
        .collect();
    let by_id: BTreeMap<&str, &QueueRow> = queue
        .iter()
        .map(|r| (r.assignment_id.as_str(), r))
        .collect();
    let mut found: BTreeMap<String, Owed> = BTreeMap::new();
    for row in &holes.rows {
        let gone = match row.state.as_str() {
            "gone" => true,
            "not_started" => false,
            _ => continue,
        };
        let Some(id) = &row.assignment_id else {
            return Err(DispatchError::Reply {
                tool: HOLES_TOOL,
                why: format!("a {} row on {} names no assignment", row.state, row.card_id),
            });
        };
        let queued = by_id.get(id.as_str());
        let entry = found.entry(id.clone()).or_insert_with(|| Owed {
            card: row.card_id.clone(),
            assignment_id: id.clone(),
            assignee: row
                .assignee
                .clone()
                .or_else(|| queued.and_then(|q| q.assignee.clone())),
            gone: false,
            holder_unknown: unknown.contains(id.as_str()),
            on_board: queued.map(|q| q.card_on_board),
            rank: queued.and_then(|q| q.rank),
        });
        entry.gone |= gone;
    }
    let mut owed: Vec<Owed> = found.into_values().collect();
    owed.sort_by(|a, b| {
        (a.rank.is_none(), a.rank, &a.card, &a.assignment_id).cmp(&(
            b.rank.is_none(),
            b.rank,
            &b.card,
            &b.assignment_id,
        ))
    });
    Ok(owed)
}

/// What the launcher knows of the agent a duty is assigned to.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Home {
    /// Ready to spawn.
    Ready,
    /// No agent home under that name, or one the launcher refuses to read; the reason says which.
    Unknown(String),
    /// The record holds no worktree.
    NoWorktree,
    /// A recorded worktree is gone from disk.
    MissingWorktree(String),
    /// A session recorded for it is running.
    Live(u32),
}

/// What dispatch does for one owed duty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Action {
    Spawn { agent: String },
    Comment { body: String },
    Skip { why: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Step {
    pub owed: Owed,
    pub action: Action,
}

/// The step for each owed duty. `home` reads the launcher's own records for an assignee. An agent
/// is spawned once per run, for its first duty in queue order; `hylla_board_next` gives it the
/// rest.
pub fn plan(owed: &[Owed], root: &Path, mut home: impl FnMut(&str) -> Home) -> Vec<Step> {
    let mut started: BTreeMap<String, String> = BTreeMap::new();
    let mut steps = Vec::new();
    for o in owed {
        let what = if o.gone { "gone" } else { "not_started" };
        let action = match (&o.assignee, o.on_board) {
            (_, None) => Action::Skip {
                why: format!(
                    "the queue shows no row for assignment {}; read the board again",
                    o.assignment_id
                ),
            },
            (_, Some(false)) => Action::Skip {
                why: "its card is no longer on the board".to_owned(),
            },
            (None, _) => Action::Comment {
                body: format!(
                    "hylla-agent dispatch cannot start anyone on this card: its duty {} reads \
                     {what} but names no assignee. Assign it to an agent.",
                    o.assignment_id
                ),
            },
            (Some(who), _) if !o.gone && !o.holder_unknown => Action::Skip {
                why: format!(
                    "the board shows {who} holding its name: a live session that has not taken \
                     the card. Nudge it; a second session is refused"
                ),
            },
            (Some(who), _) => match started.get(who) {
                Some(card) => Action::Skip {
                    why: format!(
                        "{who} is started this run on {card}; hylla_board_next gives it this \
                         card next"
                    ),
                },
                None => match home(who) {
                    Home::Ready => {
                        started.insert(who.clone(), o.card.clone());
                        Action::Spawn { agent: who.clone() }
                    }
                    Home::Live(pid) => Action::Skip {
                        why: format!("{who} already has a live session (pid {pid})"),
                    },
                    Home::Unknown(why) => Action::Comment {
                        body: format!(
                            "hylla-agent dispatch cannot start {who} on this card (its duty \
                             reads {what}): {why}. Make it with `hylla-agent new {who} --role \
                             <role>` under {root}, or assign the duty to an agent that has a \
                             home.",
                            root = root.display()
                        ),
                    },
                    Home::NoWorktree => Action::Comment {
                        body: format!(
                            "hylla-agent dispatch cannot start {who} on this card (its duty \
                             reads {what}): {who} has no worktree recorded. Record one with \
                             `hylla-agent worktree add {who} <path>`."
                        ),
                    },
                    Home::MissingWorktree(path) => Action::Comment {
                        body: format!(
                            "hylla-agent dispatch cannot start {who} on this card (its duty \
                             reads {what}): its recorded worktree {path} does not exist. Make \
                             it with wt, or drop it with `hylla-agent worktree drop {who} \
                             {path}`."
                        ),
                    },
                },
            },
        };
        steps.push(Step {
            owed: o.clone(),
            action,
        });
    }
    steps
}

/// What the launcher's records say of `name`.
pub fn home_of(place: &Place, name: &str) -> Home {
    let (_, records) = match place.agent(name) {
        Ok(found) => found,
        Err(LaunchError::BadName { .. } | LaunchError::NoSuchAgent { .. }) => {
            return Home::Unknown(format!("no agent home is named {name}"));
        }
        Err(e) => return Home::Unknown(format!("its agent home is refused: {e}")),
    };
    let record: AgentRecord = match read_json(&records.as_std_path().join(RECORD_FILE)) {
        Ok(record) => record,
        Err(e) => return Home::Unknown(format!("its record cannot be read: {e}")),
    };
    if record.name != name {
        return Home::Unknown(format!("its record names {:?} instead", record.name));
    }
    if record.worktrees.is_empty() {
        return Home::NoWorktree;
    }
    if let Some(gone) = record
        .worktrees
        .iter()
        .find(|wt| !wt.as_std_path().is_dir())
    {
        return Home::MissingWorktree(gone.to_string());
    }
    match live_pid(place, name) {
        Ok(Some(pid)) => Home::Live(pid),
        Ok(None) => Home::Ready,
        Err(e) => Home::Unknown(format!("its session state cannot be read: {e}")),
    }
}

/// Dispatch's own board session: minted for the launcher's name over the orchestrator ceiling.
pub struct Board {
    session: Option<Session>,
    run_dir: camino::Utf8PathBuf,
    data_root: camino::Utf8PathBuf,
}

/// What dispatch's board session is minted with.
#[derive(Debug, Clone)]
pub struct BoardSpec<'a> {
    pub hylla: &'a Utf8Path,
    pub data_dir: Option<&'a Utf8Path>,
    pub server_name: &'a str,
    pub cwd: &'a Path,
    pub timeout_secs: u64,
}

impl Board {
    pub fn open(spec: &BoardSpec<'_>) -> Result<Self, DispatchError> {
        let program = gate::check_program(spec.hylla.as_std_path())?;
        let minted = gate::mint(
            MintRequest {
                program: &program,
                data_dir: spec.data_dir,
                cwd: spec.cwd,
                ceiling: DISPATCH_CEILING,
                channel: gate::LAUNCHER_CHANNEL,
                server_name: spec.server_name,
            },
            Instant::now() + MINT_TIMEOUT,
        )?;
        // Dropped on a failed start, `board` still removes the run dir.
        let mut board = Board {
            session: None,
            run_dir: minted.run_dir.clone(),
            data_root: minted.data_root,
        };
        board.session = Some(Session::start(&minted.server, spec.cwd, spec.timeout_secs)?);
        Ok(board)
    }

    fn call(&mut self, tool: &'static str, args: Value) -> Result<Value, DispatchError> {
        let session = self.session.as_mut().ok_or(BoardError::Closed)?;
        let result = session.call(tool, args)?;
        structured(&result).ok_or_else(|| DispatchError::Reply {
            tool,
            why: format!("no JSON in {result}"),
        })
    }

    /// The holes, and every queue row the reader may see, every page followed.
    pub fn read(&mut self) -> Result<(Value, Vec<QueueRow>), DispatchError> {
        let holes = self.call(HOLES_TOOL, json!({}))?;
        let mut rows = Vec::new();
        let mut cursor: Option<String> = None;
        loop {
            let args = match &cursor {
                Some(c) => json!({"cursor": c}),
                None => json!({}),
            };
            let page: QueuePage =
                serde_json::from_value(self.call(QUEUE_TOOL, args)?).map_err(|e| {
                    DispatchError::Reply {
                        tool: QUEUE_TOOL,
                        why: e.to_string(),
                    }
                })?;
            rows.extend(page.rows);
            match (page.truncated, page.next_cursor) {
                (true, Some(next)) => cursor = Some(next),
                (true, None) => {
                    return Err(DispatchError::Reply {
                        tool: QUEUE_TOOL,
                        why: "a truncated page gave no next_cursor".to_owned(),
                    });
                }
                (false, _) => break,
            }
        }
        Ok((holes, rows))
    }

    /// Comments on `card` as the launcher, addressed to orch.
    pub fn comment(&mut self, card: &str, body: &str) -> Result<(), DispatchError> {
        let session = self.session.as_mut().ok_or(BoardError::Closed)?;
        session.call(
            COMMENT_TOOL,
            json!({"card_key": card, "author": gate::LAUNCHER_CHANNEL, "to": [RECIPIENT], "body": body}),
        )?;
        Ok(())
    }

    /// Stops the session and removes the run dir its mint made.
    pub fn close(mut self) -> Result<(), DispatchError> {
        if let Some(session) = self.session.take() {
            session.close();
        }
        gate::remove_run_dir(&self.run_dir, &self.data_root, gate::LAUNCHER_CHANNEL)?;
        self.run_dir = camino::Utf8PathBuf::new();
        Ok(())
    }
}

impl Drop for Board {
    fn drop(&mut self) {
        drop(self.session.take());
        if !self.run_dir.as_str().is_empty() {
            // The run already failed; tidying must not hide the error that matters.
            let _ = gate::remove_run_dir(&self.run_dir, &self.data_root, gate::LAUNCHER_CHANNEL);
        }
    }
}
