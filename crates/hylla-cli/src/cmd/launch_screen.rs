//! The launch screen: `hylla launch` with no type and no name, in a terminal a person opened.
//!
//! A person picks an agent type, then a start profile: the type's own first, then every profile
//! saved for this project and for the user. The call step shows the profile's call: the model,
//! the endpoint and each before word as a field, then every component in order as a row with
//! its words and where it was found. The person swaps a row for another saved component, edits
//! a word in place, adds a row of a saved component or of their own words, or takes a row out.
//! Then the first prompt and the name, and the whole call to read, to start or to save as a new
//! start component or start profile, for this project or for the user. [`Screen`] holds the steps
//! and answers each key; [`draw`] paints one frame of it. Neither touches the terminal or the store,
//! so a test drives both alone. [`run`] owns the terminal, or asks the same steps as plain numbered
//! line prompts when input or output is not a terminal, or with `--plain`. What the screen shows
//! comes from the core: its list of the stored agent types, its list of the saved start rows,
//! its preview of the call after every change, the rows of that preview with their words and
//! what the change did to each, its own words for a refusal, and its lines for a save. A change
//! the core refuses is not kept: the call stays as the core last read it.

use std::io::{self, IsTerminal as _, Write as _};
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::Context as _;
use hylla_runtime::{
    LaunchAsk, LaunchPreview, LaunchRows, LaunchType, RowComponent, StopSignal, TerminalSignals,
    launch_preview, launch_rows, launch_types, save_call,
};
use hylla_settings::{CallRow, CallSave, LaunchCall, LineSource, LineWord, SettingsDb};
use ratatui_core::layout::{Constraint, Layout, Position};
use ratatui_core::style::{Color, Modifier, Style};
use ratatui_core::terminal::{Frame, Terminal};
use ratatui_core::text::{Line, Span};
use ratatui_crossterm::CrosstermBackend;
use ratatui_crossterm::crossterm::ExecutableCommand as _;
use ratatui_crossterm::crossterm::cursor::Show;
use ratatui_crossterm::crossterm::event::{
    self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind,
    KeyModifiers,
};
use ratatui_crossterm::crossterm::terminal::{
    EnterAlternateScreen, LeaveAlternateScreen, disable_raw_mode, enable_raw_mode,
};
use ratatui_widgets::block::Block;
use ratatui_widgets::borders::BorderType;
use ratatui_widgets::paragraph::Paragraph;

use crate::cmd::common::{self, HostEnv};
use crate::cmd::launch::{LaunchArgs, LaunchReport, unix};

/// The one accent colour: the selected row and the step.
const ACCENT: Color = Color::Cyan;

/// The mark beside a word whose value the save makes.
const MADE_MARK: &str = "(made when you start it)";

/// What a person who leaves is told.
const LEFT: &str = "you left; nothing was started";

/// What the list shows in the profile column of a type that names no start profile.
const NO_PROFILE: &str = "-";

/// The before word that names the endpoint the program talks to. The call step shows it as a
/// field of its own.
const ENDPOINT_VAR: &str = "ANTHROPIC_BASE_URL";

/// The entry of the add list that adds a row of the person's own words.
const OWN_WORDS: &str = "your own words";

/// What a person who changes a row taken out for this launch is told.
const DROPPED_ROW: &str = "this row is taken out for this launch: d puts it back, then change it";

/// The profile column of `row`.
fn profile_label(row: &LaunchType) -> &str {
    row.profile.as_deref().unwrap_or(NO_PROFILE)
}

/// The step the screen is at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Pick an agent type.
    Pick,
    /// Pick a start profile.
    Profile,
    /// Read and change the call, row by row.
    Call,
    /// Write the first prompt, and give the new agent its name or leave it to the naming rule.
    Prompt,
    /// Read the whole call, then start it or save it.
    Review,
}

impl Step {
    /// The step's number and name.
    fn title(self) -> &'static str {
        match self {
            Self::Pick => "1 of 5: pick an agent type",
            Self::Profile => "2 of 5: pick a start profile",
            Self::Call => "3 of 5: the call",
            Self::Prompt => "4 of 5: the first prompt and the name",
            Self::Review => "5 of 5: the whole call",
        }
    }
}

/// What a launch of the picked type is asked with.
#[derive(Clone, PartialEq, Eq)]
pub struct Request {
    /// The agent type's name.
    pub type_name: String,
    /// The launch's own call: the start profile picked and every change, as the core takes it.
    pub call: LaunchCall,
    /// The first prompt; `None` leaves it out.
    pub prompt: Option<String>,
    /// The person's own words, in order.
    pub extra: Vec<String>,
    /// The new agent's name; `None` leaves it to the type's naming rule.
    pub name: Option<String>,
}

/// Shows the size of the prompt and the count of the person's own words, never their text: a
/// `Debug` form ends up in logs. The call shows only its counts. The name is shown: it is no secret.
impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request")
            .field("type_name", &self.type_name)
            .field("call", &self.call)
            .field(
                "prompt",
                &self
                    .prompt
                    .as_ref()
                    .map(|text| format!("<{} bytes>", text.len())),
            )
            .field("extra", &self.extra.len())
            .field("name", &self.name)
            .finish()
    }
}

/// What the screen asks of its caller after a key.
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Next {
    /// Draw again and wait for the next key.
    Stay,
    /// Ask the core for its preview of this launch, and hand the answer to
    /// [`Screen::on_answer`].
    Preview(Request),
    /// Restore the terminal, then start this launch.
    Start(Request),
    /// Ask the core to save this of the launch's call, and hand the answer to
    /// [`Screen::on_saved`].
    Save(Request, CallSave),
    /// Leave with nothing saved or started.
    Leave,
}

/// The core's answer to a preview.
#[derive(Debug, Clone)]
pub enum Answer {
    /// The call the launch would make.
    Call(Box<LaunchPreview>),
    /// The core's words for a refusal.
    Refused(String),
}

/// The core's answer to a save.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SaveAnswer {
    /// The core's line for each row it saved.
    Saved(Vec<String>),
    /// The core's words for a refusal; nothing was saved.
    Refused(String),
}

/// One place of the picked start profile, and the person's changes to it.
#[derive(Debug, Clone, PartialEq, Eq)]
struct PlaceEdit {
    /// The component the profile names at this place.
    own: String,
    /// The saved component swapped in for this launch.
    used: Option<String>,
    /// Each word given for this launch, counted from one, and its text.
    words: Vec<(usize, String)>,
    /// Whether the place is taken out for this launch.
    dropped: bool,
}

impl PlaceEdit {
    /// The component that stands at the place now.
    fn component(&self) -> &str {
        self.used.as_deref().unwrap_or(&self.own)
    }
}

/// The person's changes to the picked start profile's call, as fields and rows. It makes the
/// [`LaunchCall`] the core takes; the core alone decides what line it makes.
#[derive(Clone, Default, PartialEq, Eq)]
struct CallEdit {
    /// The profile's places, in order.
    places: Vec<PlaceEdit>,
    /// Each row added for this launch: the place, counted from one, it stands before (one past
    /// the last puts it at the end), and the saved component.
    adds: Vec<(usize, String)>,
    /// The person's own words, as a row; `None` when there is no such row.
    yours: Option<Vec<String>>,
    /// The model for this launch; empty takes the profile's default.
    model: String,
    /// The profile's default model; empty names none.
    default_model: String,
    /// The endpoint for this launch; empty sets none.
    endpoint: String,
    /// The endpoint the profile's before text sets.
    endpoint_was: Option<String>,
    /// The before words for this launch, the endpoint's aside, each `NAME=VALUE`.
    before: Vec<String>,
    /// The profile's own before words, the endpoint's aside.
    before_was: Vec<String>,
}

/// The name of a `NAME=VALUE` word.
fn name_of(word: &str) -> &str {
    word.split_once('=').map_or(word, |(name, _)| name)
}

impl CallEdit {
    /// The call of `profile` as saved, with no change; empty when the core lists no such profile.
    fn of(profile: Option<&hylla_runtime::RowProfile>) -> Self {
        let Some(profile) = profile else {
            return Self::default();
        };
        let mut endpoint_was = None;
        let mut before_was = Vec::new();
        for word in &profile.before {
            match word.split_once('=') {
                Some((ENDPOINT_VAR, value)) => endpoint_was = Some(value.to_owned()),
                _ => before_was.push(word.clone()),
            }
        }
        Self {
            places: profile
                .places
                .iter()
                .map(|name| PlaceEdit {
                    own: name.as_str().to_owned(),
                    used: None,
                    words: Vec::new(),
                    dropped: false,
                })
                .collect(),
            adds: Vec::new(),
            yours: None,
            model: String::new(),
            default_model: profile.model.clone(),
            endpoint: endpoint_was.clone().unwrap_or_default(),
            endpoint_was,
            before: before_was.clone(),
            before_was,
        }
    }

    /// The launch's call for the start profile `profile` (`None` for the type's own), each change in
    /// the form its flag takes.
    fn call(&self, profile: Option<String>) -> LaunchCall {
        let mut set: Vec<String> = self
            .before
            .iter()
            .filter(|word| !self.before_was.contains(word))
            .cloned()
            .collect();
        let mut unset: Vec<String> = self
            .before_was
            .iter()
            .map(|word| name_of(word))
            .filter(|name| !self.before.iter().any(|word| name_of(word) == *name))
            .map(str::to_owned)
            .collect();
        if self.endpoint_was.as_deref() != Some(self.endpoint.as_str()) {
            if !self.endpoint.is_empty() {
                set.push(format!("{ENDPOINT_VAR}={}", self.endpoint));
            } else if self.endpoint_was.is_some() {
                unset.push(ENDPOINT_VAR.to_owned());
            }
        }
        let mut call = LaunchCall {
            profile,
            model: (!self.model.is_empty() && self.model != self.default_model)
                .then(|| self.model.clone()),
            set,
            unset,
            ..LaunchCall::default()
        };
        for (at, place) in self.places.iter().enumerate() {
            let number = at + 1;
            // A dropped place takes no other change: the core refuses a place changed twice.
            if place.dropped {
                call.drops.push(number.to_string());
                continue;
            }
            if let Some(used) = &place.used {
                call.uses.push(format!("{number}={used}"));
            }
            let mut words = place.words.clone();
            words.sort_by_key(|(word, _)| *word);
            call.words.extend(
                words
                    .iter()
                    .map(|(word, text)| format!("{number}.{word}={text}")),
            );
        }
        call.adds = self
            .adds
            .iter()
            .map(|(before, name)| format!("{before}={name}"))
            .collect();
        call
    }

    /// The add that puts a row right before `row`: the place it stands before, counted from one,
    /// and its index among the added rows. One past the last place for none, and for the person's
    /// own words, which the screen first maps to the row after them. Before an added row, the new row takes that row's index, so it lists first.
    fn add_before(&self, row: Option<RowAt>) -> PickFor {
        let end = PickFor::Add(self.places.len() + 1, self.adds.len());
        match row {
            Some(RowAt::Place(at)) => PickFor::Add(at + 1, self.adds.len()),
            Some(RowAt::Added(at)) => self
                .adds
                .get(at)
                .map_or(end, |(before, _)| PickFor::Add(*before, at)),
            Some(RowAt::Yours) | None => end,
        }
    }
}

/// One row of the call step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowAt {
    /// A place of the start profile, by its index.
    Place(usize),
    /// A row added for this launch, by its index among the added rows.
    Added(usize),
    /// The person's own words.
    Yours,
}

/// One line of the call step a person can pick.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Item {
    Model,
    Endpoint,
    /// A before word, by its index.
    Before(usize),
    /// The line that adds a before word.
    NewBefore,
    Row(RowAt),
}

/// What a one-line box changes when it is kept.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LineFor {
    Model,
    Endpoint,
    Before(usize),
    NewBefore,
    /// A word of a place: the place's index and the word's index, both from zero.
    Word(usize, usize),
}

/// What a pick from the list of saved components does.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PickFor {
    Swap(RowAt),
    /// Adds a row before this place, counted from one, at this index among the added rows.
    Add(usize, usize),
}

/// What a save of the whole call writes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SaveKind {
    Profile,
    /// The words at this place of the start profile, counted from one.
    Component(usize),
}

/// A change the screen is in the middle of.
#[derive(Clone)]
enum Edit {
    Line {
        what: LineFor,
        text: TextBox,
    },
    /// A row's words, with the selected word.
    Words {
        row: RowAt,
        word: usize,
    },
    /// The list of saved components, with the selected entry.
    Pick {
        what: PickFor,
        selected: usize,
    },
    /// The person's own words, one per line.
    Yours(TextBox),
    /// Which place to save as a component, with the selected entry.
    SavePlace {
        selected: usize,
    },
    /// The name to save under, and whether the row goes in the user's rows.
    SaveName {
        kind: SaveKind,
        name: TextBox,
        user: bool,
    },
}

/// The word as a row shows it: as it is, or quoted when it holds a space or is empty.
fn shown_word(word: &str) -> String {
    if word.is_empty() || word.contains(char::is_whitespace) {
        format!("{word:?}")
    } else {
        word.to_owned()
    }
}

/// A text box of many lines whose cursor always stands on a character boundary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
struct TextBox {
    text: String,
    /// A byte index into `text`.
    cursor: usize,
}

impl TextBox {
    fn text(&self) -> &str {
        &self.text
    }

    /// Puts `text` in the box, with the cursor at its end.
    fn set(&mut self, text: String) {
        self.cursor = text.len();
        self.text = text;
    }

    fn insert(&mut self, text: &str) {
        self.text.insert_str(self.cursor, text);
        self.cursor += text.len();
    }

    fn left(&mut self) {
        if let Some((at, _)) = self.text[..self.cursor].char_indices().next_back() {
            self.cursor = at;
        }
    }

    fn right(&mut self) {
        if let Some(letter) = self.text[self.cursor..].chars().next() {
            self.cursor += letter.len_utf8();
        }
    }

    /// To the start of the cursor's line.
    fn home(&mut self) {
        self.cursor = self.text[..self.cursor].rfind('\n').map_or(0, |at| at + 1);
    }

    /// To the end of the cursor's line.
    fn end(&mut self) {
        self.cursor = self.text[self.cursor..]
            .find('\n')
            .map_or(self.text.len(), |at| self.cursor + at);
    }

    fn backspace(&mut self) {
        let end = self.cursor;
        self.left();
        self.text.replace_range(self.cursor..end, "");
    }

    fn delete(&mut self) {
        let start = self.cursor;
        self.right();
        self.text.replace_range(start..self.cursor, "");
        self.cursor = start;
    }

    /// Answers an editing key. Enter makes a new line.
    fn on_key(&mut self, key: KeyEvent) {
        match key.code {
            KeyCode::Char(letter)
                if !key
                    .modifiers
                    .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
            {
                self.insert(letter.encode_utf8(&mut [0; 4]));
            }
            KeyCode::Enter => self.insert("\n"),
            KeyCode::Left => self.left(),
            KeyCode::Right => self.right(),
            KeyCode::Home => self.home(),
            KeyCode::End => self.end(),
            KeyCode::Backspace => self.backspace(),
            KeyCode::Delete => self.delete(),
            _ => {}
        }
    }

    /// The line the cursor is on, and its column in characters.
    fn cursor_at(&self) -> (usize, usize) {
        let before = &self.text[..self.cursor];
        let line_start = before.rfind('\n').map_or(0, |at| at + 1);
        (
            before.matches('\n').count(),
            before[line_start..].chars().count(),
        )
    }
}

/// The launch screen's state: the step, the lists, the selections, the person's changes, the
/// text boxes, and the core's last answer.
pub struct Screen {
    types: Vec<LaunchType>,
    /// The saved start rows a launch in this folder finds, as the core lists them.
    rows: LaunchRows,
    filter: String,
    /// The selected row, as a place among the rows the filter shows.
    selected: usize,
    step: Step,
    /// The picked type, as an index into `types`.
    picked: Option<usize>,
    /// The type's own start profile in this project, as the core's first preview names it.
    type_profile: String,
    /// The selected entry of the profile step.
    profile_at: usize,
    /// The picked start profile; `None` for the type's own.
    profile: Option<String>,
    call: CallEdit,
    /// The call as the core last read it at the call step; a change the core refuses goes back
    /// to it.
    read_call: Option<CallEdit>,
    /// The core's last reading of the call at the profile and call steps, so going back to the
    /// call step from a refused whole call shows the rows again.
    call_read: Option<Box<LaunchPreview>>,
    /// The start profile `call` was made for, so going back and picking it again keeps the
    /// changes.
    call_for: Option<String>,
    /// The selected line of the call step.
    item: usize,
    edit: Option<Edit>,
    prompt: TextBox,
    /// The core's words for why the prompt is skipped.
    prompt_skipped: Option<String>,
    /// The new agent's name, one line.
    name: TextBox,
    /// Whether the name box, not the prompt box, takes the keys of the prompt step.
    on_name: bool,
    answer: Option<Answer>,
    /// The core's words for the last refusal or save, or for a taken name while the prompt
    /// step shows.
    note: Option<String>,
    /// The first row of the whole call that is shown.
    scroll: usize,
}

impl Screen {
    /// A screen at its first step, listing `types`, with the saved start rows `rows`.
    #[must_use]
    pub fn new(types: Vec<LaunchType>, rows: LaunchRows) -> Self {
        Self {
            types,
            rows,
            filter: String::new(),
            selected: 0,
            step: Step::Pick,
            picked: None,
            type_profile: String::new(),
            profile_at: 0,
            profile: None,
            call: CallEdit::default(),
            read_call: None,
            call_read: None,
            call_for: None,
            item: 0,
            edit: None,
            prompt: TextBox::default(),
            prompt_skipped: None,
            name: TextBox::default(),
            on_name: false,
            answer: None,
            note: None,
            scroll: 0,
        }
    }

    /// The step the screen is at.
    #[must_use]
    pub fn step(&self) -> Step {
        self.step
    }

    /// The text of the first prompt's box.
    #[must_use]
    pub fn prompt_text(&self) -> &str {
        self.prompt.text()
    }

    /// The core's words for the last refusal or save, or for a taken name while the prompt
    /// step shows.
    #[must_use]
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// Answers one key. Ctrl-C leaves from every step; Esc closes a change in the middle, else
    /// goes back one step, and leaves from the first.
    pub fn on_key(&mut self, key: KeyEvent) -> Next {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if control && key.code == KeyCode::Char('c') {
            return Next::Leave;
        }
        if let Some(edit) = self.edit.take() {
            return self.on_edit_key(edit, key, control);
        }
        if key.code == KeyCode::Esc {
            return self.back();
        }
        match self.step {
            Step::Pick => self.on_pick_key(key, control),
            Step::Profile => self.on_profile_key(key),
            Step::Call => self.on_call_key(key, control),
            Step::Prompt => self.on_prompt_key(key, control),
            Step::Review => self.on_review_key(key),
        }
    }

    /// Takes pasted text. In the prompt and the person's own words it goes in whole, line
    /// breaks and all; in a one-line box and in the list control characters are dropped, line
    /// breaks too. A paste never moves on; in the list it filters.
    pub fn on_paste(&mut self, text: &str) -> Next {
        let one_line = text.replace(char::is_control, "");
        let lines = text.replace("\r\n", "\n").replace('\r', "\n");
        match &mut self.edit {
            Some(Edit::Line { text, .. } | Edit::SaveName { name: text, .. }) => {
                text.insert(&one_line);
                return Next::Stay;
            }
            Some(Edit::Yours(text)) => {
                text.insert(&lines);
                return Next::Stay;
            }
            Some(_) => return Next::Stay,
            None => {}
        }
        match self.step {
            Step::Pick => {
                self.filter
                    .extend(text.chars().filter(|letter| !letter.is_control()));
                self.selected = 0;
                self.note = None;
            }
            Step::Prompt if self.on_name => self.name.insert(&one_line),
            Step::Prompt => self.prompt.insert(&lines),
            Step::Profile | Step::Call | Step::Review => {}
        }
        Next::Stay
    }

    /// Takes the core's answer to the last [`Next::Preview`]. After a type is picked it opens the
    /// profile step, or stays at the list with the core's words when the core refuses the type.
    /// After a profile is picked it opens the call step, or stays with the core's words. At the
    /// call step it shows the answer beside the call. After the name it shows the whole call or
    /// the refusal. The core says whether the profile has a place for a first prompt.
    pub fn on_answer(&mut self, answer: Answer) {
        match self.step {
            Step::Pick => match answer {
                Answer::Call(call) => {
                    self.type_profile = if call.type_profile.is_empty() {
                        call.profile.clone()
                    } else {
                        call.type_profile.clone()
                    };
                    self.profile_at = 0;
                    self.step = Step::Profile;
                }
                Answer::Refused(words) => {
                    self.picked = None;
                    self.note = Some(words);
                }
            },
            Step::Profile => match answer {
                Answer::Call(call) => {
                    self.prompt_skipped = call.no_prompt_place();
                    self.call_read = Some(call.clone());
                    self.answer = Some(Answer::Call(call));
                    self.read_call = Some(self.call.clone());
                    self.item = self.item.min(self.items().len().saturating_sub(1));
                    self.step = Step::Call;
                }
                Answer::Refused(words) => self.note = Some(words),
            },
            Step::Call => match answer {
                Answer::Call(call) => {
                    self.prompt_skipped = call.no_prompt_place();
                    self.call_read = Some(call.clone());
                    self.answer = Some(Answer::Call(call));
                    self.read_call = Some(self.call.clone());
                }
                Answer::Refused(words) => match self.read_call.clone() {
                    Some(read) => {
                        self.call = read;
                        self.note = Some(format!(
                            "the core refuses that change, so the call stays as it was: {words}"
                        ));
                    }
                    None => self.answer = Some(Answer::Refused(words)),
                },
            },
            Step::Prompt => {
                self.answer = Some(answer);
                self.scroll = 0;
                self.step = Step::Review;
            }
            Step::Review => {}
        }
    }

    /// Takes the core's answer to the last [`Next::Save`]: its lines, or its words for a refusal,
    /// shown at the whole call. `rows`, when given, are the saved start rows as the core lists them
    /// after the save.
    pub fn on_saved(&mut self, answer: SaveAnswer, rows: Option<LaunchRows>) {
        self.note = Some(match answer {
            SaveAnswer::Saved(lines) => lines.join("; "),
            SaveAnswer::Refused(words) => words,
        });
        if let Some(rows) = rows {
            self.rows = rows;
        }
    }

    /// Takes the report of the last [`Next::Start`]. A start the core stopped because the given
    /// name is taken opens the name again with the core's words, and its line for a record of an
    /// earlier boot it took the name over from before it stopped, every answer kept, and gives
    /// `None`: the screen goes on. Any other report ends the screen, and comes back as `Some`.
    #[must_use]
    pub fn on_started(&mut self, report: LaunchReport) -> Option<LaunchReport> {
        match report {
            LaunchReport::Stopped {
                name_taken: Some(words),
                took_over,
                ..
            } => {
                self.step = Step::Prompt;
                self.on_name = true;
                self.note = Some(match took_over {
                    Some(line) => format!("{words} {line}"),
                    None => words,
                });
                None
            }
            other => Some(other),
        }
    }

    /// The indexes into `types` of the rows the filter shows.
    fn shown(&self) -> Vec<usize> {
        let filter = self.filter.to_lowercase();
        self.types
            .iter()
            .enumerate()
            .filter(|(_, row)| row.name.to_lowercase().contains(&filter))
            .map(|(at, _)| at)
            .collect()
    }

    fn down(&mut self) {
        if self.selected + 1 < self.shown().len() {
            self.selected += 1;
        }
    }

    /// While no filter is typed, j, k and q are keys; after that every letter filters.
    fn on_pick_key(&mut self, key: KeyEvent, control: bool) -> Next {
        self.note = None;
        let letters_are_keys = self.filter.is_empty() && !control;
        let code = key.code;
        if code == KeyCode::Up || (letters_are_keys && code == KeyCode::Char('k')) {
            self.selected = self.selected.saturating_sub(1);
        } else if code == KeyCode::Down || (letters_are_keys && code == KeyCode::Char('j')) {
            self.down();
        } else if letters_are_keys && code == KeyCode::Char('q') {
            return Next::Leave;
        } else {
            match code {
                KeyCode::Enter => return self.pick(),
                KeyCode::Backspace => {
                    self.filter.pop();
                    self.selected = 0;
                }
                KeyCode::Char(letter) if !control => {
                    self.filter.push(letter);
                    self.selected = 0;
                }
                _ => {}
            }
        }
        Next::Stay
    }

    /// Picks the selected type, and asks the core for its preview with the type's own call:
    /// whether it can start the type, and which start profile is the type's own here.
    fn pick(&mut self) -> Next {
        let Some(index) = self.shown().get(self.selected).copied() else {
            return Next::Stay;
        };
        let Some(row) = self.types.get(index) else {
            return Next::Stay;
        };
        let type_name = row.name.clone();
        self.picked = Some(index);
        self.profile = None;
        self.call = CallEdit::default();
        self.read_call = None;
        self.call_read = None;
        self.call_for = None;
        self.prompt_skipped = None;
        self.answer = None;
        Next::Preview(Request {
            type_name,
            call: LaunchCall::default(),
            prompt: None,
            extra: Vec::new(),
            name: None,
        })
    }

    /// The entries of the profile step: the type's own first, as `None`, then every other saved
    /// start profile, by name.
    fn profile_entries(&self) -> Vec<(Option<String>, String)> {
        let mut entries = vec![(None, self.type_profile.clone())];
        entries.extend(
            self.rows
                .profiles
                .iter()
                .filter(|row| row.name.as_str() != self.type_profile)
                .map(|row| {
                    (
                        Some(row.name.as_str().to_owned()),
                        row.name.as_str().to_owned(),
                    )
                }),
        );
        entries
    }

    fn on_profile_key(&mut self, key: KeyEvent) -> Next {
        self.note = None;
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.profile_at = self.profile_at.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j')
                if self.profile_at + 1 < self.profile_entries().len() =>
            {
                self.profile_at += 1;
            }
            KeyCode::Enter => return self.choose_profile(),
            KeyCode::Char('q') => return Next::Leave,
            _ => {}
        }
        Next::Stay
    }

    /// Picks the selected start profile, and asks the core for its preview. Its call starts as
    /// saved; the profile the call was already made for keeps every change to it.
    fn choose_profile(&mut self) -> Next {
        let Some((profile, name)) = self.profile_entries().get(self.profile_at).cloned() else {
            return Next::Stay;
        };
        self.profile = profile;
        if self.call_for.as_deref() != Some(name.as_str()) {
            self.call = CallEdit::of(self.rows.profile(&name));
            self.call_for = Some(name);
            self.read_call = None;
            self.item = 0;
        }
        self.note = None;
        self.preview()
    }

    /// The lines of the call step a person can pick, in order: the model, the endpoint, each
    /// before word, the line that adds one, then every row.
    fn items(&self) -> Vec<Item> {
        let mut items = vec![Item::Model, Item::Endpoint];
        items.extend((0..self.call.before.len()).map(Item::Before));
        items.push(Item::NewBefore);
        items.extend(self.rows().into_iter().map(Item::Row));
        items
    }

    fn selected_item(&self) -> Option<Item> {
        self.items().get(self.item).copied()
    }

    fn on_call_key(&mut self, key: KeyEvent, control: bool) -> Next {
        self.note = None;
        let item = self.selected_item();
        match key.code {
            KeyCode::Up | KeyCode::Char('k') => self.item = self.item.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') if self.item + 1 < self.items().len() => {
                self.item += 1;
            }
            KeyCode::Enter => match item {
                Some(Item::Row(RowAt::Place(at))) if self.dropped(at) => {
                    self.note = Some(DROPPED_ROW.to_owned());
                }
                Some(item) => self.open(item),
                None => {}
            },
            KeyCode::Char('s') => match item {
                Some(Item::Row(RowAt::Place(at))) if self.dropped(at) => {
                    self.note = Some(DROPPED_ROW.to_owned());
                }
                Some(Item::Row(row @ (RowAt::Place(_) | RowAt::Added(_)))) => {
                    self.edit = Some(Edit::Pick {
                        what: PickFor::Swap(row),
                        selected: 0,
                    });
                }
                _ => self.note = Some("pick a row of a component to swap it".to_owned()),
            },
            KeyCode::Char('a') => {
                let row = match item {
                    Some(Item::Row(row)) => Some(row),
                    _ => None,
                };
                self.edit = Some(Edit::Pick {
                    what: self.add_before(row),
                    selected: 0,
                });
            }
            KeyCode::Tab => return self.go_on(),
            KeyCode::Char('d') if control => return self.go_on(),
            KeyCode::Char('d') | KeyCode::Delete => {
                if let Some(item) = item {
                    return self.remove(item);
                }
            }
            KeyCode::Char('q') => return Next::Leave,
            _ => {}
        }
        Next::Stay
    }

    /// Goes on to the prompt step when the core reads the call; else stays with the words why.
    fn go_on(&mut self) -> Next {
        if matches!(self.answer, Some(Answer::Call(_))) {
            self.step = Step::Prompt;
            self.on_name = self.prompt_skipped.is_some();
            self.note = None;
        } else {
            self.note = Some("the core refuses this call: change it before you go on".to_owned());
        }
        Next::Stay
    }

    /// Opens the change of `item`.
    fn open(&mut self, item: Item) {
        let line = |what, text: &str| {
            let mut boxed = TextBox::default();
            boxed.set(text.to_owned());
            Edit::Line { what, text: boxed }
        };
        self.edit = Some(match item {
            Item::Model => line(LineFor::Model, &self.call.model),
            Item::Endpoint => line(LineFor::Endpoint, &self.call.endpoint),
            Item::Before(at) => line(
                LineFor::Before(at),
                self.call.before.get(at).map_or("", String::as_str),
            ),
            Item::NewBefore => line(LineFor::NewBefore, ""),
            Item::Row(RowAt::Yours) => {
                let mut boxed = TextBox::default();
                boxed.set(self.call.yours.clone().unwrap_or_default().join("\n"));
                Edit::Yours(boxed)
            }
            Item::Row(row) => Edit::Words { row, word: 0 },
        });
    }

    /// The call the core last read, at the call step and after.
    fn read(&self) -> Option<&LaunchPreview> {
        match &self.answer {
            Some(Answer::Call(call)) => Some(call),
            _ => None,
        }
    }

    /// The rows of the call in line order, as the core's preview lists them, with the person's
    /// own words as a row where the core puts them.
    fn rows(&self) -> Vec<RowAt> {
        let Some(call) = self.read() else {
            return Vec::new();
        };
        let mut rows: Vec<RowAt> = call
            .rows
            .iter()
            .filter_map(|row| match (row.place, row.added) {
                (Some(place), _) => Some(RowAt::Place(place - 1)),
                (None, Some(added)) => Some(RowAt::Added(added)),
                (None, None) => None,
            })
            .collect();
        if self.call.yours.is_some() {
            let at = call.extra_row.unwrap_or(rows.len()).min(rows.len());
            rows.insert(at, RowAt::Yours);
        }
        rows
    }

    /// The row the core's preview lists for `row`.
    fn core_row(&self, row: RowAt) -> Option<&CallRow> {
        self.read()?.rows.iter().find(|found| match row {
            RowAt::Place(at) => found.place == Some(at + 1),
            RowAt::Added(at) => found.place.is_none() && found.added == Some(at),
            RowAt::Yours => false,
        })
    }

    /// The number a person reads for `row`, counted from one; 0 for a row not listed.
    fn row_number(&self, row: RowAt) -> usize {
        self.rows()
            .iter()
            .position(|at| *at == row)
            .map_or(0, |at| at + 1)
    }

    /// Whether place `at` of the start profile is taken out for this launch.
    fn dropped(&self, at: usize) -> bool {
        self.call.places.get(at).is_some_and(|place| place.dropped)
    }

    /// The component a row holds, as the core read it.
    fn row_component(&self, row: RowAt) -> Option<&str> {
        self.core_row(row).map(|found| found.component.as_str())
    }

    /// A row's words as the core read them, every word given for this launch in place, or the
    /// person's own words.
    fn row_words(&self, row: RowAt) -> Vec<String> {
        if row == RowAt::Yours {
            return self.call.yours.clone().unwrap_or_default();
        }
        self.core_row(row)
            .map(|found| found.words.iter().map(|word| word.text.clone()).collect())
            .unwrap_or_default()
    }

    /// Keeps the text of a one-line box, and asks the core for its preview.
    fn keep_line(&mut self, what: LineFor, text: &str) -> Next {
        let text = text.trim().to_owned();
        let call = &mut self.call;
        // A before word that sets the endpoint's name is the endpoint field, so the call never
        // changes that name twice.
        if let LineFor::Before(_) | LineFor::NewBefore = what
            && let Some((ENDPOINT_VAR, value)) = text.split_once('=')
        {
            if let LineFor::Before(at) = what
                && at < call.before.len()
            {
                call.before.remove(at);
            }
            call.endpoint = value.trim().to_owned();
            return self.preview();
        }
        match what {
            LineFor::Model => call.model = text,
            LineFor::Endpoint => call.endpoint = text,
            LineFor::Before(at) if at < call.before.len() => {
                if text.is_empty() {
                    call.before.remove(at);
                } else {
                    call.before[at] = text;
                }
            }
            LineFor::Before(_) => {}
            LineFor::NewBefore => {
                if !text.is_empty() {
                    call.before.push(text);
                }
            }
            LineFor::Word(at, word) => {
                let saved = call
                    .places
                    .get(at)
                    .and_then(|place| self.rows.component(place.component()))
                    .and_then(|found| found.words.get(word))
                    .cloned();
                let Some(place) = call.places.get_mut(at) else {
                    return Next::Stay;
                };
                place.words.retain(|(given, _)| *given != word + 1);
                if saved.as_deref() != Some(text.as_str()) {
                    place.words.push((word + 1, text));
                }
            }
        }
        self.preview()
    }

    /// Puts the saved component `name` in for `what`, or with `None`, a row of the person's own
    /// words, and asks the core for its preview.
    fn keep_pick(&mut self, what: PickFor, name: Option<String>) -> Next {
        match (what, name) {
            (PickFor::Swap(RowAt::Place(at)), Some(name)) => {
                if let Some(place) = self.call.places.get_mut(at) {
                    place.used = (name != place.own).then_some(name);
                    place.words.clear();
                }
            }
            (PickFor::Swap(RowAt::Added(at)), Some(name)) => {
                if let Some(added) = self.call.adds.get_mut(at) {
                    added.1 = name;
                }
            }
            (PickFor::Add(before, at), Some(name)) => {
                let at = at.min(self.call.adds.len());
                self.call.adds.insert(at, (before, name));
            }
            (PickFor::Add(..), None) => {
                self.call.yours.get_or_insert_with(Vec::new);
                self.edit = Some(Edit::Yours(TextBox::default()));
                return Next::Stay;
            }
            (PickFor::Swap(RowAt::Yours), _) | (PickFor::Swap(_), None) => return Next::Stay,
        }
        self.preview()
    }

    /// Takes `item` out, or for a place of the profile puts it back, and asks the core for its
    /// preview.
    fn remove(&mut self, item: Item) -> Next {
        let call = &mut self.call;
        match item {
            Item::Model => call.model.clear(),
            Item::Endpoint => call.endpoint.clear(),
            Item::Before(at) if at < call.before.len() => {
                call.before.remove(at);
            }
            Item::Before(_) | Item::NewBefore => return Next::Stay,
            Item::Row(RowAt::Place(at)) => {
                if let Some(place) = call.places.get_mut(at) {
                    place.dropped = !place.dropped;
                    place.used = None;
                    place.words.clear();
                }
            }
            Item::Row(RowAt::Added(at)) if at < call.adds.len() => {
                call.adds.remove(at);
            }
            Item::Row(RowAt::Added(_)) => return Next::Stay,
            Item::Row(RowAt::Yours) => call.yours = None,
        }
        self.item = self.item.min(self.items().len().saturating_sub(1));
        self.preview()
    }

    /// The entries of the list of saved components for `what`: for an add, the person's own words
    /// first, as `None`, while the call has no row of them.
    fn pick_entries(&self, what: PickFor) -> Vec<Option<&RowComponent>> {
        let mut entries = Vec::new();
        if matches!(what, PickFor::Add(..)) && self.call.yours.is_none() {
            entries.push(None);
        }
        entries.extend(self.rows.components.iter().map(Some));
        entries
    }

    /// The places of the start profile whose words a save may keep as a component: each that
    /// stands, by its index.
    fn save_places(&self) -> Vec<usize> {
        self.call
            .places
            .iter()
            .enumerate()
            .filter(|(_, place)| !place.dropped)
            .map(|(at, _)| at)
            .collect()
    }

    /// Answers a key while a change is open. Esc closes it with nothing kept.
    fn on_edit_key(&mut self, edit: Edit, key: KeyEvent, control: bool) -> Next {
        if key.code == KeyCode::Esc {
            // The row an add of own words made goes with the box it opened.
            if matches!(edit, Edit::Yours(_)) && self.call.yours.as_ref().is_some_and(Vec::is_empty)
            {
                self.call.yours = None;
            }
            return Next::Stay;
        }
        let up = matches!(key.code, KeyCode::Up | KeyCode::Char('k'));
        let down = matches!(key.code, KeyCode::Down | KeyCode::Char('j'));
        match edit {
            Edit::Line { what, mut text } => {
                if key.code == KeyCode::Enter {
                    return self.keep_line(what, text.text());
                }
                text.on_key(key);
                self.edit = Some(Edit::Line { what, text });
            }
            Edit::Words { row, word } => {
                let count = self.row_words(row).len();
                let word = match key.code {
                    KeyCode::Left | KeyCode::Char('h') => word.saturating_sub(1),
                    KeyCode::Right | KeyCode::Char('l') if word + 1 < count => word + 1,
                    KeyCode::Enter => return self.open_word(row, word),
                    _ => word,
                };
                self.edit = Some(Edit::Words { row, word });
            }
            Edit::Pick { what, selected } => {
                let count = self.pick_entries(what).len();
                if key.code == KeyCode::Enter {
                    let name = self
                        .pick_entries(what)
                        .get(selected)
                        .copied()
                        .map(|entry| entry.map(|found| found.name.as_str().to_owned()));
                    return match name {
                        Some(name) => self.keep_pick(what, name),
                        None => Next::Stay,
                    };
                }
                let selected = if up {
                    selected.saturating_sub(1)
                } else if down && selected + 1 < count {
                    selected + 1
                } else {
                    selected
                };
                self.edit = Some(Edit::Pick { what, selected });
            }
            Edit::Yours(mut text) => {
                if key.code == KeyCode::Tab || (control && key.code == KeyCode::Char('d')) {
                    let words: Vec<String> = text
                        .text()
                        .split('\n')
                        .filter(|word| !word.is_empty())
                        .map(str::to_owned)
                        .collect();
                    self.call.yours = (!words.is_empty()).then_some(words);
                    return self.preview();
                }
                text.on_key(key);
                self.edit = Some(Edit::Yours(text));
            }
            Edit::SavePlace { selected } => {
                let places = self.save_places();
                if key.code == KeyCode::Enter {
                    if let Some(at) = places.get(selected) {
                        self.edit = Some(Edit::SaveName {
                            kind: SaveKind::Component(at + 1),
                            name: TextBox::default(),
                            user: self.rows.project.is_none(),
                        });
                    }
                    return Next::Stay;
                }
                let selected = if up {
                    selected.saturating_sub(1)
                } else if down && selected + 1 < places.len() {
                    selected + 1
                } else {
                    selected
                };
                self.edit = Some(Edit::SavePlace { selected });
            }
            Edit::SaveName {
                kind,
                mut name,
                mut user,
            } => match key.code {
                KeyCode::Enter if !name.text().is_empty() => {
                    return self.save(kind, name.text().to_owned(), user);
                }
                KeyCode::Tab => {
                    user = !user;
                    self.edit = Some(Edit::SaveName { kind, name, user });
                }
                KeyCode::Enter => self.edit = Some(Edit::SaveName { kind, name, user }),
                _ => {
                    name.on_key(key);
                    self.edit = Some(Edit::SaveName { kind, name, user });
                }
            },
        }
        Next::Stay
    }

    /// Opens word `word` of `row` in a box. The core changes words only at the profile's own places,
    /// so another row says so and stays.
    fn open_word(&mut self, row: RowAt, word: usize) -> Next {
        match row {
            RowAt::Place(at) => {
                let mut text = TextBox::default();
                text.set(self.row_words(row).get(word).cloned().unwrap_or_default());
                self.edit = Some(Edit::Line {
                    what: LineFor::Word(at, word),
                    text,
                });
            }
            RowAt::Added(_) | RowAt::Yours => {
                self.note = Some(
                    "a word can be changed only at a place of the start profile; save the call \
                     as a new profile first, then change it there"
                        .to_owned(),
                );
                self.edit = Some(Edit::Words { row, word });
            }
        }
        Next::Stay
    }

    /// Asks the core to save the call: as the new start profile `name`, or the words of one place
    /// as the new start component `name`, for this project or, with `user`, for the user.
    fn save(&mut self, kind: SaveKind, name: String, user: bool) -> Next {
        let Some(request) = self.request() else {
            return Next::Stay;
        };
        let save = match kind {
            SaveKind::Profile => CallSave {
                profile: Some(name),
                user,
                ..CallSave::default()
            },
            SaveKind::Component(place) => CallSave {
                components: vec![format!("{place}:{name}")],
                user,
                ..CallSave::default()
            },
        };
        Next::Save(request, save)
    }

    fn on_prompt_key(&mut self, key: KeyEvent, control: bool) -> Next {
        let go_on = key.code == KeyCode::Tab || (control && key.code == KeyCode::Char('d'));
        if !self.on_name {
            if go_on {
                self.on_name = true;
            } else {
                self.prompt.on_key(key);
            }
            return Next::Stay;
        }
        if go_on || key.code == KeyCode::Enter {
            self.note = None;
            return self.preview();
        }
        self.name.on_key(key);
        Next::Stay
    }

    fn on_review_key(&mut self, key: KeyEvent) -> Next {
        let readable = matches!(self.answer, Some(Answer::Call(_)));
        match key.code {
            KeyCode::Enter => return self.start(),
            KeyCode::Char('q') => return Next::Leave,
            KeyCode::Up | KeyCode::Char('k') => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') if self.scroll + 1 < self.call_rows().len() => {
                self.scroll += 1;
            }
            KeyCode::Char('p') if readable => {
                self.edit = Some(Edit::SaveName {
                    kind: SaveKind::Profile,
                    name: TextBox::default(),
                    user: self.rows.project.is_none(),
                });
            }
            KeyCode::Char('c') if readable && !self.save_places().is_empty() => {
                self.edit = Some(Edit::SavePlace { selected: 0 });
            }
            _ => {}
        }
        Next::Stay
    }

    fn back(&mut self) -> Next {
        match self.step {
            Step::Pick if !self.filter.is_empty() => {
                self.filter.clear();
                self.selected = 0;
            }
            Step::Pick => return Next::Leave,
            Step::Profile => {
                self.note = None;
                self.step = Step::Pick;
            }
            Step::Call => {
                self.note = None;
                self.step = Step::Profile;
            }
            Step::Prompt => {
                self.note = None;
                if self.on_name && self.prompt_skipped.is_none() {
                    self.on_name = false;
                } else {
                    self.step = Step::Call;
                    // The whole call may be refused for the name alone; the call step shows
                    // the call as the core last read it there.
                    if let Some(read) = self.call_read.clone() {
                        self.answer = Some(Answer::Call(read));
                    }
                }
            }
            Step::Review => {
                self.note = None;
                self.on_name = true;
                self.step = Step::Prompt;
            }
        }
        Next::Stay
    }

    /// Asks the core for its preview of the launch as it stands.
    fn preview(&self) -> Next {
        self.request().map_or(Next::Stay, Next::Preview)
    }

    /// Starts the call the core showed; a refused call does not start.
    fn start(&self) -> Next {
        match (&self.answer, self.request()) {
            (Some(Answer::Call(_)), Some(request)) => Next::Start(request),
            _ => Next::Stay,
        }
    }

    /// The first prompt, when one is written and the profile has a place for it.
    fn prompt(&self) -> Option<&str> {
        let text = self.prompt.text();
        (self.prompt_skipped.is_none() && !text.is_empty()).then_some(text)
    }

    /// The person's own words.
    fn extra_words(&self) -> Vec<String> {
        self.call.yours.clone().unwrap_or_default()
    }

    /// The name written for the new agent; `None` when the line is empty.
    fn given_name(&self) -> Option<&str> {
        let text = self.name.text();
        (!text.is_empty()).then_some(text)
    }

    fn picked_row(&self) -> Option<&LaunchType> {
        self.picked.and_then(|at| self.types.get(at))
    }

    fn request(&self) -> Option<Request> {
        Some(Request {
            type_name: self.picked_row()?.name.clone(),
            call: self.call.call(self.profile.clone()),
            prompt: self.prompt().map(str::to_owned),
            extra: self.extra_words(),
            // The name is asked at the prompt step, so the steps before it preview the call
            // without it: a name the core refuses never blocks a change of the call.
            name: matches!(self.step, Step::Prompt | Step::Review)
                .then(|| self.given_name().map(str::to_owned))
                .flatten(),
        })
    }

    /// The add that puts a new row right before `row`, as the call step lists it. Before the
    /// person's own words it stands before the row they precede, so it lists right before them.
    fn add_before(&self, row: Option<RowAt>) -> PickFor {
        if row == Some(RowAt::Yours) {
            let rows = self.rows();
            let next = rows
                .iter()
                .position(|at| *at == RowAt::Yours)
                .and_then(|at| rows.get(at + 1).copied());
            return self.call.add_before(next);
        }
        self.call.add_before(row)
    }

    /// The name of the picked start profile.
    fn profile_name(&self) -> &str {
        self.profile.as_deref().unwrap_or(&self.type_profile)
    }

    /// Where the saved row `home` was found, as a person reads it.
    fn home_words(home: Option<hylla_settings::RowHome>) -> &'static str {
        home.map_or("not found here", hylla_settings::RowHome::label)
    }

    /// One line a person reads for `item` of the call step. A row says its number, its
    /// component, where that was found, its words and what this launch changed of it.
    fn item_line(&self, item: Item) -> String {
        let call = &self.call;
        match item {
            Item::Model if call.model.is_empty() && call.default_model.is_empty() => {
                "model: none given; the type's own".to_owned()
            }
            Item::Model if call.model.is_empty() => {
                format!("model: {}, the profile's default", call.default_model)
            }
            Item::Model => format!("model: {}", call.model),
            Item::Endpoint if call.endpoint.is_empty() => {
                format!("endpoint ({ENDPOINT_VAR}): none set")
            }
            Item::Endpoint => format!("endpoint ({ENDPOINT_VAR}): {}", call.endpoint),
            Item::Before(at) => {
                format!("before: {}", call.before.get(at).map_or("", String::as_str))
            }
            Item::NewBefore => "+ a before word".to_owned(),
            Item::Row(row) => {
                let number = self.row_number(row);
                let words: Vec<String> = self
                    .row_words(row)
                    .iter()
                    .map(|word| shown_word(word))
                    .collect();
                let words = if words.is_empty() {
                    "no words".to_owned()
                } else {
                    words.join(" ")
                };
                let Some(found) = self.core_row(row) else {
                    return format!("{number}. {OWN_WORDS}: {words}");
                };
                let mut line = format!(
                    "{number}. {} ({}): {words}",
                    found.component.as_str(),
                    found.home.label()
                );
                if found.dropped {
                    line.push_str(" (taken out for this launch)");
                }
                if let Some(own) = &found.swapped_from {
                    line.push_str(&format!(
                        " (swapped for this launch; the profile's own is {})",
                        own.as_str()
                    ));
                }
                if found.added.is_some() {
                    line.push_str(" (added for this launch)");
                }
                if found.words_given {
                    line.push_str(" (words changed for this launch)");
                }
                line
            }
        }
    }

    /// The line of the core's answer at the call step: where the rows came from, or its words
    /// for a refusal.
    fn core_line(&self) -> Option<(String, bool)> {
        match &self.answer {
            Some(Answer::Call(call)) => Some((call.rows_line(), false)),
            Some(Answer::Refused(words)) => {
                Some((format!("The core refuses this call: {words}"), true))
            }
            None => None,
        }
    }

    /// The rows of the whole call: the core's call, or its refusal.
    fn call_rows(&self) -> Vec<Row> {
        match &self.answer {
            None => Vec::new(),
            Some(Answer::Call(call)) => self.call_view(call),
            Some(Answer::Refused(words)) => vec![
                Row::new(Kind::Refusal, "The core refused this call:"),
                Row::new(Kind::Word, words.clone()),
                Row::new(Kind::Keys, "Esc to go back"),
            ],
        }
    }

    /// The type, the core's lines for its name, its start profile and the program, then every
    /// word of `call` in order with its source, the person's own words at their place, and the
    /// prompt, in the word the core names, as its first line and its size.
    fn call_view(&self, call: &LaunchPreview) -> Vec<Row> {
        let mut rows = vec![
            Row::new(Kind::Head, format!("agent type {}", call.type_name)),
            Row::new(Kind::Head, call.name_line()),
            Row::new(Kind::Head, format!("start profile {}", call.profile)),
            Row::new(Kind::Head, call.program_line()),
            Row::new(
                Kind::Hint,
                "every word of the call, in order, with where it comes from:",
            ),
        ];
        let extra = self.extra_words();
        let prompt = self.prompt();
        let prompt_at = call.prompt_at;
        let extra_at = call.extra_at.filter(|at| *at < call.words.len());
        for (at, word) in call.words.iter().enumerate() {
            if extra_at == Some(at) {
                rows.extend(yours(&extra));
            }
            let prompt = prompt.filter(|_| prompt_at == Some(at));
            rows.push(word_row(word, call.made_at.contains(&at), prompt));
        }
        if extra_at.is_none() {
            rows.extend(yours(&extra));
        }
        rows
    }

    /// The keys that work now.
    fn keys(&self) -> &'static str {
        match &self.edit {
            Some(Edit::Line { .. }) => return "Enter keep · Esc cancel · Ctrl-C leave",
            Some(Edit::Words { .. }) => return "←→ pick a word · Enter edit it · Esc back",
            Some(Edit::Pick { .. } | Edit::SavePlace { .. }) => {
                return "↑↓ move · Enter pick · Esc cancel";
            }
            Some(Edit::Yours(_)) => return "Enter new word · Tab/Ctrl-D keep · Esc cancel",
            Some(Edit::SaveName { .. }) => {
                return "Enter save · Tab this project or every project · Esc cancel";
            }
            None => {}
        }
        match self.step {
            Step::Pick if self.filter.is_empty() => {
                "↑↓ j k move · Enter pick · letters filter · q/Esc leave"
            }
            Step::Pick => "↑↓ move · Enter pick · Backspace edit filter · Esc clear",
            Step::Profile => "↑↓ j k move · Enter pick · Esc back · q leave",
            Step::Call => {
                "↑↓ move · Enter edit · s swap · a add · d remove · Tab next · Esc back · q leave"
            }
            Step::Prompt if self.on_name => "Enter/Tab/Ctrl-D next · Esc back · Ctrl-C leave",
            Step::Prompt => "Enter new line · Tab/Ctrl-D to the name · Esc back · Ctrl-C leave",
            Step::Review if matches!(self.answer, Some(Answer::Call(_))) => {
                "Enter start · p save as a profile · c save a row as a component · ↑↓ scroll · \
                 Esc back · q leave"
            }
            Step::Review => "Esc back · q leave",
        }
    }

    fn body_title(&self) -> &str {
        match (self.step, self.picked_row()) {
            (Step::Pick, _) | (_, None) => "agent types",
            (_, Some(row)) => &row.name,
        }
    }

    /// The body's lines, wrapped to `width`.
    fn body(&self, width: usize) -> Body {
        if let Some(edit) = &self.edit {
            return self.edit_body(edit, width);
        }
        match self.step {
            Step::Pick => self.pick_body(width),
            Step::Profile => self.profile_body(width),
            Step::Call => self.call_body(width),
            Step::Prompt => self.prompt_body(width),
            Step::Review => {
                let mut body = Body::new();
                if let Some(note) = &self.note {
                    body.push(vec![Span::styled(note.clone(), accent())], width);
                }
                let starts: Vec<usize> = self
                    .call_rows()
                    .iter()
                    .map(|row| body.push(row.spans(), width))
                    .collect();
                body.anchor = Anchor::Top(starts.get(self.scroll).copied().unwrap_or(0));
                body
            }
        }
    }

    fn pick_body(&self, width: usize) -> Body {
        let mut body = Body::new();
        if let Some(note) = &self.note {
            body.push(vec![Span::styled(note.clone(), accent())], width);
        }
        if !self.filter.is_empty() {
            body.push(
                vec![
                    Span::styled("filter: ", dim()),
                    Span::raw(self.filter.clone()),
                ],
                width,
            );
        }
        let shown: Vec<&LaunchType> = self
            .shown()
            .into_iter()
            .filter_map(|at| self.types.get(at))
            .collect();
        if shown.is_empty() {
            let none = if self.types.is_empty() {
                "No agent type is stored."
            } else {
                "No agent type matches the filter."
            };
            body.push(vec![Span::styled(none, dim())], width);
            return body;
        }
        let name_width = shown
            .iter()
            .map(|row| row.name.chars().count())
            .fold("type".len(), usize::max);
        let profile_width = shown
            .iter()
            .map(|row| profile_label(row).chars().count())
            .fold("start profile".len(), usize::max);
        body.push(
            vec![Span::styled(
                format!(
                    "  {:<name_width$}  {:<profile_width$}  naming rule",
                    "type", "start profile"
                ),
                dim(),
            )],
            width,
        );
        for (place, row) in shown.iter().enumerate() {
            let selected = place == self.selected;
            let text = format!(
                "{} {:<name_width$}  {:<profile_width$}  {}",
                if selected { "›" } else { " " },
                row.name,
                profile_label(row),
                row.naming_rule
            );
            let mut style = if selected {
                accent().add_modifier(Modifier::BOLD)
            } else {
                Style::new()
            };
            if row.not_startable.is_some() {
                style = style.add_modifier(Modifier::DIM);
            }
            let at = body.push(vec![Span::styled(text, style)], width);
            if selected {
                body.anchor = Anchor::Focus(at);
            }
            if let Some(words) = &row.not_startable {
                body.push(vec![Span::styled(format!("  {words}"), dim())], width);
            }
        }
        body
    }

    /// The line a person reads for one entry of the profile step.
    fn profile_line(&self, at: usize, entry: &(Option<String>, String)) -> String {
        let (profile, name) = entry;
        let found = self.rows.profile(name);
        let home = Self::home_words(found.map(|row| row.home));
        let own = if profile.is_none() {
            ", the type's own"
        } else {
            ""
        };
        let places = found.map_or(0, |row| row.places.len());
        format!("{}. {name}{own}: {home}; components: {places}", at + 1)
    }

    fn profile_body(&self, width: usize) -> Body {
        let mut body = Body::new();
        if let Some(note) = &self.note {
            body.push(vec![Span::styled(note.clone(), accent())], width);
        }
        let type_name = self.picked_row().map_or("", |row| row.name.as_str());
        body.push(
            vec![Span::styled(
                format!(
                    "The start profile for {type_name}: the type's own first, then every \
                     profile saved for this project and for you."
                ),
                dim(),
            )],
            width,
        );
        for (at, entry) in self.profile_entries().iter().enumerate() {
            let selected = at == self.profile_at;
            let style = if selected {
                accent().add_modifier(Modifier::BOLD)
            } else {
                Style::new()
            };
            let mark = if selected { "› " } else { "  " };
            let line = body.push(
                vec![Span::styled(
                    format!("{mark}{}", self.profile_line(at, entry)),
                    style,
                )],
                width,
            );
            if selected {
                body.anchor = Anchor::Focus(line);
            }
        }
        body
    }

    fn call_body(&self, width: usize) -> Body {
        let mut body = Body::new();
        if let Some(note) = &self.note {
            body.push(vec![Span::styled(note.clone(), accent())], width);
        }
        if let Some((line, refused)) = self.core_line() {
            let style = if refused { accent() } else { dim() };
            body.push(vec![Span::styled(line, style)], width);
        }
        body.push(
            vec![Span::styled(
                format!(
                    "start profile {}: the fields, then each row of the call in order.",
                    self.profile_name()
                ),
                dim(),
            )],
            width,
        );
        for (at, item) in self.items().into_iter().enumerate() {
            let selected = at == self.item;
            let style = if selected {
                accent().add_modifier(Modifier::BOLD)
            } else {
                Style::new()
            };
            let mark = if selected { "› " } else { "  " };
            let line = body.push(
                vec![Span::styled(
                    format!("{mark}{}", self.item_line(item)),
                    style,
                )],
                width,
            );
            if selected {
                body.anchor = Anchor::Focus(line);
            }
        }
        body
    }

    fn prompt_body(&self, width: usize) -> Body {
        let mut body = Body::new();
        let type_name = self.picked_row().map_or("", |row| row.name.as_str());
        if let Some(why) = &self.prompt_skipped {
            body.push(
                vec![Span::styled(
                    format!("The first prompt is skipped: {why}"),
                    accent(),
                )],
                width,
            );
        } else {
            body.push(
                vec![Span::styled(
                    format!(
                        "The first prompt for {type_name}. The program gets it as one argument."
                    ),
                    dim(),
                )],
                width,
            );
            push_box(
                &mut body,
                &self.prompt,
                "No prompt: it is left out.",
                width,
                !self.on_name,
            );
        }
        if let Some(taken) = &self.note {
            body.push(vec![Span::styled(taken.clone(), accent())], width);
        }
        let rule = self
            .picked_row()
            .map_or("", |picked| picked.naming_rule.as_str());
        body.push(
            vec![Span::styled(
                format!("The name for {type_name}. Empty: drawn by the naming rule {rule}."),
                dim(),
            )],
            width,
        );
        push_box(&mut body, &self.name, "No name given.", width, self.on_name);
        body
    }

    fn edit_body(&self, edit: &Edit, width: usize) -> Body {
        let mut body = Body::new();
        if let Some(note) = &self.note {
            body.push(vec![Span::styled(note.clone(), accent())], width);
        }
        let head = |body: &mut Body, text: String| {
            body.push(vec![Span::styled(text, dim())], width);
        };
        let list = |body: &mut Body, lines: Vec<String>, selected: usize| {
            for (at, line) in lines.into_iter().enumerate() {
                let picked = at == selected;
                let style = if picked {
                    accent().add_modifier(Modifier::BOLD)
                } else {
                    Style::new()
                };
                let mark = if picked { "› " } else { "  " };
                let line = body.push(vec![Span::styled(format!("{mark}{line}"), style)], width);
                if picked {
                    body.anchor = Anchor::Focus(line);
                }
            }
        };
        let row_name = |row: RowAt| {
            let number = self.row_number(row);
            format!(
                "row {number}, {}",
                self.row_component(row).unwrap_or(OWN_WORDS)
            )
        };
        match edit {
            Edit::Line { what, text } => {
                head(
                    &mut body,
                    match what {
                        LineFor::Model => {
                            "The model for this launch. Empty: the profile's default.".to_owned()
                        }
                        LineFor::Endpoint => format!(
                            "The endpoint, the value of {ENDPOINT_VAR} in the before text. Empty: \
                             none is set."
                        ),
                        LineFor::Before(_) => {
                            "A before word, NAME=VALUE. Empty takes it out.".to_owned()
                        }
                        LineFor::NewBefore => "A new before word, NAME=VALUE.".to_owned(),
                        LineFor::Word(at, word) => format!(
                            "Word {} of {}, as literal text for this launch.",
                            word + 1,
                            row_name(RowAt::Place(*at))
                        ),
                    },
                );
                push_box(&mut body, text, "empty", width, true);
            }
            Edit::Words { row, word } => {
                head(
                    &mut body,
                    format!("The words of {}. Pick one to change it.", row_name(*row)),
                );
                let words = self
                    .row_words(*row)
                    .iter()
                    .enumerate()
                    .map(|(at, text)| format!("{}. {}", at + 1, shown_word(text)))
                    .collect();
                list(&mut body, words, *word);
            }
            Edit::Pick { what, selected } => {
                head(
                    &mut body,
                    match what {
                        PickFor::Swap(row) => {
                            format!("Swap {} for a saved component:", row_name(*row))
                        }
                        PickFor::Add(before, _) if *before > self.call.places.len() => {
                            "Add a row at the end of the call:".to_owned()
                        }
                        PickFor::Add(before, _) => {
                            format!("Add a row before place {before} of the start profile:")
                        }
                    },
                );
                let entries = self
                    .pick_entries(*what)
                    .into_iter()
                    .map(|entry| match entry {
                        None => {
                            format!("{OWN_WORDS}: words of yours, put where the line lets them go")
                        }
                        Some(found) => format!(
                            "{} ({}): {}",
                            found.name.as_str(),
                            found.home.label(),
                            found
                                .words
                                .iter()
                                .map(|word| shown_word(word))
                                .collect::<Vec<_>>()
                                .join(" ")
                        ),
                    })
                    .collect();
                list(&mut body, entries, *selected);
            }
            Edit::Yours(text) => {
                head(
                    &mut body,
                    "Your own words for the call, one per line. A word may hold spaces. They go \
                     where the line lets extra words go."
                        .to_owned(),
                );
                push_box(&mut body, text, "No words of yours.", width, true);
            }
            Edit::SavePlace { selected } => {
                head(
                    &mut body,
                    "Save the words of which row as a new start component?".to_owned(),
                );
                let places = self
                    .save_places()
                    .into_iter()
                    .map(|at| {
                        let row = RowAt::Place(at);
                        let number = self.row_number(row);
                        format!(
                            "row {number}: {}",
                            self.row_component(row).unwrap_or_default()
                        )
                    })
                    .collect();
                list(&mut body, places, *selected);
            }
            Edit::SaveName { kind, name, user } => {
                head(
                    &mut body,
                    match kind {
                        SaveKind::Profile => "The name of the new start profile:".to_owned(),
                        SaveKind::Component(place) => format!(
                            "The name of the new start component, from place {place} of the \
                             start profile:"
                        ),
                    },
                );
                push_box(&mut body, name, "No name yet.", width, true);
                let whose = if *user {
                    "saved for you, in every project"
                } else {
                    "saved for this project"
                };
                body.push(vec![Span::styled(whose, accent())], width);
            }
        }
        body
    }
}

/// Adds the lines of `text_box` to `body`, or `empty` when it holds nothing; with `focus` the cursor
/// stands in it.
fn push_box(body: &mut Body, text_box: &TextBox, empty: &'static str, width: usize, focus: bool) {
    let (cursor_line, cursor_column) = text_box.cursor_at();
    let cells = width.max(1);
    for (line_at, line) in text_box.text().split('\n').enumerate() {
        let spans = if text_box.text().is_empty() {
            vec![Span::styled(empty, dim())]
        } else {
            vec![Span::raw(line.to_owned())]
        };
        let at = body.push(spans, width);
        if focus && line_at == cursor_line {
            let letters: Vec<char> = line.chars().map(shown_cell).collect();
            let rows = breaks(&letters, cells);
            let (row, column) = cursor_cell(&rows, cursor_column, cells);
            if row == rows.len() {
                body.lines.push(Line::default());
            }
            body.anchor = Anchor::Focus(at + row);
            body.cursor = Some((at + row, column));
        }
    }
}

/// What one row of the call view is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Head,
    Word,
    /// A word whose value the save makes.
    Made,
    /// An extra word.
    Yours,
    /// The word that holds the first prompt, shortened.
    Prompt,
    Hint,
    /// Keys that only the screen has.
    Keys,
    Refusal,
}

/// One row of the call view: where its word comes from, and its text.
struct Row {
    source: Option<String>,
    text: String,
    kind: Kind,
}

impl Row {
    fn new(kind: Kind, text: impl Into<String>) -> Self {
        Self {
            source: None,
            text: text.into(),
            kind,
        }
    }

    fn from_source(kind: Kind, source: String, text: String) -> Self {
        Self {
            source: Some(source),
            text,
            kind,
        }
    }

    /// The row as one plain line.
    fn plain(&self) -> String {
        let mut line = self
            .source
            .as_ref()
            .map_or_else(String::new, |source| format!("{source}: "));
        line.push_str(&self.text);
        if self.kind == Kind::Made {
            line.push(' ');
            line.push_str(MADE_MARK);
        }
        line
    }

    /// The row as styled spans.
    fn spans(&self) -> Vec<Span<'static>> {
        let style = match self.kind {
            Kind::Head | Kind::Refusal => Style::new().add_modifier(Modifier::BOLD),
            Kind::Word | Kind::Made => Style::new(),
            Kind::Yours | Kind::Prompt => Style::new().add_modifier(Modifier::ITALIC),
            Kind::Hint | Kind::Keys => dim(),
        };
        let mut spans = Vec::new();
        if let Some(source) = &self.source {
            spans.push(Span::styled(format!("{source}: "), dim()));
        }
        spans.push(Span::styled(self.text.clone(), style));
        if self.kind == Kind::Made {
            spans.push(Span::styled(format!("  {MADE_MARK}"), dim()));
        }
        spans
    }
}

/// The row of one word, with its source; `made` when the core lists it among the words the save
/// makes, and `prompt` is the prompt when this word holds it.
fn word_row(word: &LineWord, made: bool, prompt: Option<&str>) -> Row {
    let source = match &word.source {
        LineSource::Before => "before".to_owned(),
        LineSource::Component(name) => name.as_str().to_owned(),
    };
    if let Some(prompt) = prompt {
        let head = word.text.strip_suffix(prompt).unwrap_or_default();
        return Row::from_source(
            Kind::Prompt,
            source,
            format!("{head}{}", prompt_summary(prompt)),
        );
    }
    let kind = if made { Kind::Made } else { Kind::Word };
    Row::from_source(kind, source, word.text.clone())
}

/// A prompt's first line and its size.
fn prompt_summary(prompt: &str) -> String {
    let first = prompt.lines().next().unwrap_or_default();
    let lines = prompt.lines().count();
    let unit = if lines == 1 { "line" } else { "lines" };
    let size = prompt.len();
    let bytes = if size == 1 { "byte" } else { "bytes" };
    format!("{first} … ({lines} {unit}, {size} {bytes})")
}

/// The rows of the extra words, or a hint at their place when there are none.
fn yours(extra: &[String]) -> Vec<Row> {
    if extra.is_empty() {
        return vec![Row::new(
            Kind::Hint,
            "your extra words go here; you gave none",
        )];
    }
    extra
        .iter()
        .map(|word| Row::from_source(Kind::Yours, "yours".to_owned(), word.clone()))
        .collect()
}

fn accent() -> Style {
    Style::new().fg(ACCENT)
}

fn dim() -> Style {
    Style::new().add_modifier(Modifier::DIM)
}

/// Where the body's window stands.
enum Anchor {
    /// Keep this line in view.
    Focus(usize),
    /// Start at this line.
    Top(usize),
}

/// The body's wrapped lines, where its window stands, and the cursor's line and column.
struct Body {
    lines: Vec<Line<'static>>,
    anchor: Anchor,
    cursor: Option<(usize, usize)>,
}

impl Body {
    fn new() -> Self {
        Self {
            lines: Vec::new(),
            anchor: Anchor::Focus(0),
            cursor: None,
        }
    }

    /// Adds one row wrapped to `width`, and gives the index of its first line.
    fn push(&mut self, spans: Vec<Span<'static>>, width: usize) -> usize {
        let at = self.lines.len();
        self.lines.extend(wrap(spans, width));
        at
    }
}

/// `spans` cut into lines of `width` characters at most, broken at spaces. A control character
/// shows as a space, so each character takes one cell. Each span keeps its style across a break.
fn wrap(spans: Vec<Span<'static>>, width: usize) -> Vec<Line<'static>> {
    let letters: Vec<(char, usize)> = spans
        .iter()
        .enumerate()
        .flat_map(|(at, span)| {
            span.content
                .chars()
                .map(move |letter| (shown_cell(letter), at))
        })
        .collect();
    let text: Vec<char> = letters.iter().map(|&(letter, _)| letter).collect();
    breaks(&text, width)
        .into_iter()
        .map(|row| {
            let mut line: Vec<(String, usize)> = Vec::new();
            for &(letter, at) in &letters[row] {
                match line.last_mut() {
                    Some((piece, of)) if *of == at => piece.push(letter),
                    _ => line.push((letter.to_string(), at)),
                }
            }
            Line::from(
                line.into_iter()
                    .map(|(piece, at)| Span::styled(piece, spans[at].style))
                    .collect::<Vec<_>>(),
            )
        })
        .collect()
}

/// The row and cell where a cursor before character `column` shows, among `rows` from
/// [`breaks`] at `cells` wide. A cursor past its row's last letter shows in the next cell, as a
/// typed letter would; when the row is full, at the start of the next row, and a row of
/// `rows.len()` means one more row is needed below the last.
fn cursor_cell(rows: &[std::ops::Range<usize>], column: usize, cells: usize) -> (usize, usize) {
    let cells = cells.max(1);
    let row = rows
        .iter()
        .rposition(|range| range.start <= column)
        .unwrap_or(0);
    let offset = column.saturating_sub(rows.get(row).map_or(0, |range| range.start));
    if offset < cells {
        (row, offset)
    } else {
        (row + 1, 0)
    }
}

/// A character as its one cell shows it: a control character as a space.
fn shown_cell(letter: char) -> char {
    if letter.is_control() { ' ' } else { letter }
}

/// The character ranges of `text`'s lines at `width` cells. A line breaks at its last space that
/// leaves it no wider than `width`, and that space is on neither line; a word longer than
/// `width` is cut at `width`. Empty text is one empty line.
fn breaks(text: &[char], width: usize) -> Vec<std::ops::Range<usize>> {
    let width = width.max(1);
    let mut rows = Vec::new();
    let mut start = 0;
    while text.len() - start > width {
        let end = start + width;
        match (start + 1..=end).rev().find(|&at| text[at] == ' ') {
            Some(space) => {
                rows.push(start..space);
                start = space + 1;
            }
            None => {
                rows.push(start..end);
                start = end;
            }
        }
    }
    rows.push(start..text.len());
    rows
}

/// The lines a body shows: all of them when they fit; else a window of them, with a mark for
/// the lines above and below it.
struct Window {
    lines: Vec<Line<'static>>,
    /// The first body line shown.
    start: usize,
    /// How many body lines are shown.
    room: usize,
    /// Rows above the first body line shown: one for the mark above, or none.
    offset: usize,
}

fn window(lines: Vec<Line<'static>>, anchor: &Anchor, height: usize) -> Window {
    let len = lines.len();
    if len <= height {
        return Window {
            lines,
            start: 0,
            room: len,
            offset: 0,
        };
    }
    let room = height.saturating_sub(2).max(1);
    let start = match *anchor {
        Anchor::Focus(at) => at.saturating_sub(room - 1),
        Anchor::Top(at) => at,
    }
    .min(len - room);
    let end = start + room;
    let mut shown = Vec::with_capacity(room + 2);
    if start > 0 {
        shown.push(Line::styled(format!("↑ {start} more above"), dim()));
    }
    shown.extend(lines.into_iter().skip(start).take(room));
    if end < len {
        shown.push(Line::styled(format!("↓ {} more below", len - end), dim()));
    }
    Window {
        lines: shown,
        start,
        room,
        offset: usize::from(start > 0),
    }
}

/// A count of cells as a terminal coordinate.
fn cells(count: usize) -> u16 {
    u16::try_from(count).unwrap_or(u16::MAX)
}

/// Paints one frame of `screen`: a title line with the step, the body in a rounded border,
/// and a footer line with the keys that work now.
pub fn draw(screen: &Screen, frame: &mut Frame<'_>) {
    let [title, body_area, footer] = Layout::vertical([
        Constraint::Length(1),
        Constraint::Min(0),
        Constraint::Length(1),
    ])
    .areas(frame.area());
    frame.render_widget(
        Paragraph::new(Line::from(vec![
            Span::styled("hylla launch", Style::new().add_modifier(Modifier::BOLD)),
            Span::raw("  "),
            Span::styled(screen.step.title(), accent()),
        ])),
        title,
    );
    let block = Block::bordered()
        .border_type(BorderType::Rounded)
        .title(format!(" {} ", screen.body_title()));
    let inner = block.inner(body_area);
    frame.render_widget(block, body_area);
    let body = screen.body(usize::from(inner.width));
    let shown = window(body.lines, &body.anchor, usize::from(inner.height));
    if let Some((line, column)) = body.cursor
        && inner.height > 0
        && (shown.start..shown.start + shown.room).contains(&line)
    {
        frame.set_cursor_position(Position::new(
            inner.x.saturating_add(cells(column)),
            inner
                .y
                .saturating_add(cells(line - shown.start + shown.offset)),
        ));
    }
    frame.render_widget(Paragraph::new(shown.lines), inner);
    frame.render_widget(Paragraph::new(Line::styled(screen.keys(), dim())), footer);
}

/// What the screen asks the core and the settings store, through the same ask the command
/// builds.
struct Core<'a> {
    env: &'a HostEnv,
    settings: SettingsDb,
}

impl Core<'_> {
    fn ask(&self, request: Request) -> anyhow::Result<LaunchAsk> {
        let call = request.call;
        unix::ask_with(
            self.settings.clone(),
            self.env,
            LaunchArgs {
                agent_type: Some(request.type_name),
                name: request.name,
                saved: None,
                prompt: request.prompt,
                prompt_file: None,
                preview: false,
                plain: false,
                extra: request.extra,
                profile: call.profile,
                model: call.model,
                set: call.set,
                unset: call.unset,
                use_component: call.uses,
                word: call.words,
                add: call.adds,
                drop: call.drops,
                reset_call: false,
                save_profile: None,
                save_component: Vec::new(),
                replace: false,
                user: false,
                start: false,
            },
        )
    }

    async fn preview(&self, request: Request) -> anyhow::Result<Answer> {
        let ask = self.ask(request)?;
        Ok(match launch_preview(&ask).await {
            Ok(call) => Answer::Call(Box::new(call)),
            Err(err) => Answer::Refused(err.to_string()),
        })
    }

    /// The core's save of `save` of `request`'s call, and the saved start rows as the core lists them
    /// after a save that wrote.
    async fn save(
        &self,
        request: Request,
        save: &CallSave,
    ) -> anyhow::Result<(SaveAnswer, Option<LaunchRows>)> {
        let ask = self.ask(request)?;
        Ok(match save_call(&ask, save).await {
            Ok(saved) => (SaveAnswer::Saved(saved.lines()), Some(self.rows().await?)),
            Err(err) => (SaveAnswer::Refused(err.to_string()), None),
        })
    }

    /// The saved start rows a launch in this folder finds.
    async fn rows(&self) -> anyhow::Result<LaunchRows> {
        let folder = std::env::current_dir().context("read this folder")?;
        launch_rows(&self.settings, &folder)
            .await
            .context("read the saved start rows")
    }
}

/// The exit status of a stop the screen makes, or of a preview the core refused.
const SCREEN_STOP: u8 = 1;

/// A stop the screen makes, in its own words: nothing was started.
fn stopped(why: &str) -> LaunchReport {
    LaunchReport::Stopped {
        stop: format!("stopped: {why}"),
        exit: SCREEN_STOP,
        name_taken: None,
        took_over: None,
    }
}

/// Runs the launch screen over the stored agent types and the saved start rows, and starts
/// what the person picks. When input or output is not a terminal, or with `plain`, the same
/// steps are plain line prompts.
///
/// # Errors
/// The data root or the settings store cannot be read, the agent types or the start rows
/// cannot be listed, the terminal or the standard streams cannot be used, or the core's ask
/// cannot be built.
pub async fn run(env: &HostEnv, plain: bool) -> anyhow::Result<LaunchReport> {
    let settings = common::open_settings_db(env).await?;
    let types = launch_types(&settings)
        .await
        .context("read the agent types")?;
    let core = Core { env, settings };
    let screen = Screen::new(types, core.rows().await?);
    if plain || !io::stdin().is_terminal() || !io::stdout().is_terminal() {
        plain_way(&core, screen).await
    } else {
        full_screen(&core, screen).await
    }
}

/// Whether the screen holds the terminal now, so a panic knows to give it back.
static SCREEN_UP: AtomicBool = AtomicBool::new(false);

/// Gives the terminal back: its normal screen, cooked mode, the cursor shown, and no
/// bracketed paste. It runs once for each time the screen took the terminal.
fn restore_terminal() {
    if SCREEN_UP.swap(false, Ordering::SeqCst) {
        let mut out = io::stdout();
        // WHY ignored: each step is tried even when one before it failed.
        let _ = out.execute(DisableBracketedPaste);
        let _ = out.execute(LeaveAlternateScreen);
        let _ = out.execute(Show);
        let _ = disable_raw_mode();
    }
}

/// Holds the terminal for the screen, and gives it back when dropped. A panic gives it back
/// too, through a panic hook, since a release build aborts on panic and drops nothing.
struct TerminalGuard;

impl TerminalGuard {
    fn take() -> io::Result<Self> {
        static HOOK: Once = Once::new();
        HOOK.call_once(|| {
            let before = std::panic::take_hook();
            std::panic::set_hook(Box::new(move |info| {
                restore_terminal();
                before(info);
            }));
        });
        SCREEN_UP.store(true, Ordering::SeqCst);
        let guard = Self;
        enable_raw_mode()?;
        io::stdout()
            .execute(EnterAlternateScreen)?
            .execute(EnableBracketedPaste)?;
        Ok(guard)
    }
}

impl Drop for TerminalGuard {
    fn drop(&mut self) {
        restore_terminal();
    }
}

/// The terminal the screen draws on.
type ScreenTerminal = Terminal<CrosstermBackend<io::Stdout>>;

/// Takes the terminal for the screen. The terminal's other screen starts empty and a new
/// `Terminal` draws every cell, so nothing is cleared: a clear asks the terminal where its
/// cursor is, and a terminal that does not answer would stop the screen. Keys that wait to be
/// read are dropped: they were typed while the screen was not shown, so none of them may answer
/// a step.
///
/// # Errors
/// The terminal cannot be put in raw mode or onto its other screen, or read.
fn hold_terminal() -> anyhow::Result<(TerminalGuard, ScreenTerminal)> {
    let guard = TerminalGuard::take().context("take the terminal")?;
    let terminal =
        Terminal::new(CrosstermBackend::new(io::stdout())).context("take the terminal")?;
    while event::poll(Duration::ZERO).context("read the keys typed before")? {
        event::read().context("read the keys typed before")?;
    }
    Ok((guard, terminal))
}

/// The screen in the terminal. It holds the terminal while the person answers the steps, and
/// gives it back for each start. A start the core stopped because the given name is taken opens
/// the screen again at the name, with every answer kept; any other end of a start ends it. The
/// screen hears the terminal's signals itself for its whole life, so a closed window ends it
/// before and after a start alike. It holds two watches: one a task waits on, which ends the
/// process while the screen is up (see [`leave_on_signal`]), and one it only asks, which keeps
/// a signal that came while the screen was down for the screen and the next start.
///
/// # Errors
/// The terminal's signals cannot be heard, the terminal cannot be taken the first time, drawn
/// on or read, the core's preview cannot be asked, or the core's ask cannot be built.
async fn full_screen(core: &Core<'_>, screen: Screen) -> anyhow::Result<LaunchReport> {
    // WHY made before the waiting watch: so a signal that watch takes while the screen is down
    // is still here.
    let mut heard = TerminalSignals::watch().context("hear the terminal's signals")?;
    let signals = TerminalSignals::watch().context("hear the terminal's signals")?;
    let watch = leave_on_signal(signals);
    let report = screens(core, screen, &mut heard).await;
    watch.abort();
    report
}

/// Ends this process when a signal of the terminal arrives while the screen holds the terminal:
/// it gives the terminal back and exits with 128 and the signal's number, as the signal's own
/// default would have. It signals nothing. While the screen does not hold the terminal, this
/// lets the signal go: the screen's other watch still holds it, and so does a running start.
///
/// WHY the process ends here and the screen does not return: the read of a key cannot be
/// interrupted, and on a terminal whose window is closed it never returns.
fn leave_on_signal(mut signals: TerminalSignals) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        loop {
            let signal = signals.next().await;
            if SCREEN_UP.load(Ordering::SeqCst) {
                restore_terminal();
                std::process::exit(i32::from(signal.exit_status()));
            }
        }
    })
}

/// The end of the screen when `signal`, a terminal's signal, arrived while the screen did not
/// hold the terminal: the start's own stop words and take-over line when it had some, and the
/// signal's exit status.
/// The screen does not open again after one: on a closed terminal no second signal follows, and
/// the screen's read of a key would never return.
fn left_by_signal(signal: Option<StopSignal>, taken: Option<TakenStop>) -> Option<LaunchReport> {
    signal.map(|signal| {
        let (stop, took_over) = taken.map_or_else(
            || (LEFT.to_owned(), None),
            |taken| (taken.stop, taken.took_over),
        );
        LaunchReport::Stopped {
            stop,
            exit: signal.exit_status(),
            name_taken: None,
            took_over,
        }
    })
}

/// The end of the screen when the person left it: the start's own take-over line when the
/// screen opened again after a start that took a name over and stopped.
fn left_by_hand(taken: Option<TakenStop>) -> LaunchReport {
    let mut report = stopped(LEFT);
    if let LaunchReport::Stopped { took_over, .. } = &mut report {
        *took_over = taken.and_then(|taken| taken.took_over);
    }
    report
}

/// The core's report of the last start the screen opened again after: its stop words, exit
/// status and take-over line.
#[derive(Clone)]
struct TakenStop {
    stop: String,
    exit: u8,
    took_over: Option<String>,
}

/// The screen and its starts, one after the other, until a start ends the command or the
/// person leaves. `heard` is the watch this asks, and each start asks, for a signal that came
/// while the screen did not hold the terminal.
///
/// # Errors
/// As [`full_screen`], but for the signals.
async fn screens(
    core: &Core<'_>,
    mut screen: Screen,
    heard: &mut TerminalSignals,
) -> anyhow::Result<LaunchReport> {
    let mut taken: Option<TakenStop> = None;
    loop {
        if let Some(report) = left_by_signal(heard.heard(), taken.clone()) {
            return Ok(report);
        }
        let (guard, terminal) = match hold_terminal() {
            Ok(held) => held,
            Err(err) => {
                let Some(taken) = taken else {
                    return Err(err.context("open the launch screen"));
                };
                return Ok(LaunchReport::Stopped {
                    stop: format!(
                        "{}; the launch screen could not open again: {err:#}",
                        taken.stop
                    ),
                    exit: taken.exit,
                    name_taken: None,
                    took_over: taken.took_over,
                });
            }
        };
        if let Some(report) = left_by_signal(heard.heard(), taken.clone()) {
            drop(terminal);
            drop(guard);
            return Ok(report);
        }
        let held = on_screen(core, &mut screen, guard, terminal).await?;
        let Some(ask) = held else {
            return Ok(left_by_hand(taken));
        };
        let report = unix::start_after(ask, || heard.heard()).await;
        if let LaunchReport::Stopped {
            stop,
            exit,
            took_over,
            ..
        } = &report
        {
            taken = Some(TakenStop {
                stop: stop.clone(),
                exit: *exit,
                took_over: took_over.clone(),
            });
        }
        if let Some(report) = screen.on_started(report) {
            return Ok(report);
        }
    }
}

/// Answers keys on the screen until the person starts a launch or leaves. It gives the terminal
/// back before it returns: the core's ask of the start, or `None` when the person left.
///
/// # Errors
/// The screen cannot be drawn, a key cannot be read, the core's preview cannot be asked, or
/// the core's ask cannot be built.
async fn on_screen(
    core: &Core<'_>,
    screen: &mut Screen,
    guard: TerminalGuard,
    mut terminal: ScreenTerminal,
) -> anyhow::Result<Option<LaunchAsk>> {
    loop {
        terminal
            .draw(|frame| draw(screen, frame))
            .context("draw the launch screen")?;
        let next = match event::read().context("read a key")? {
            Event::Key(key) if key.kind != KeyEventKind::Release => screen.on_key(key),
            Event::Paste(text) => screen.on_paste(&text),
            _ => Next::Stay,
        };
        match next {
            Next::Stay => {}
            Next::Preview(request) => screen.on_answer(core.preview(request).await?),
            Next::Save(request, save) => {
                let (answer, rows) = core.save(request, &save).await?;
                screen.on_saved(answer, rows);
            }
            Next::Start(request) => {
                let ask = core.ask(request)?;
                drop(terminal);
                drop(guard);
                return Ok(Some(ask));
            }
            Next::Leave => return Ok(None),
        }
    }
}

/// Prints one line on standard output.
fn say(text: &str) -> io::Result<()> {
    let mut out = io::stdout();
    writeln!(out, "{text}")?;
    out.flush()
}

/// One line of standard input with its line break taken off; `None` at its end.
fn read_line() -> io::Result<Option<String>> {
    let mut line = String::new();
    if io::stdin().read_line(&mut line)? == 0 {
        return Ok(None);
    }
    if line.ends_with('\n') {
        line.pop();
        if line.ends_with('\r') {
            line.pop();
        }
    }
    Ok(Some(line))
}

/// Asks `question` on standard output and reads the answer.
fn ask_line(question: &str) -> io::Result<Option<String>> {
    let mut out = io::stdout();
    write!(out, "{question}")?;
    out.flush()?;
    read_line()
}

/// Lines up to one that holds only "."; `None` when the input ends first.
fn read_until_dot() -> io::Result<Option<String>> {
    let mut lines = Vec::new();
    loop {
        match read_line()? {
            None => return Ok(None),
            Some(line) if line == "." => return Ok(Some(lines.join("\n"))),
            Some(line) => lines.push(line),
        }
    }
}

/// The screen's steps as plain numbered line prompts: no cursor moves and no colour.
async fn plain_way(core: &Core<'_>, mut screen: Screen) -> anyhow::Result<LaunchReport> {
    if let Some(stop) = plain_pick(core, &mut screen).await? {
        return Ok(stop);
    }
    if let Some(stop) = plain_profile(core, &mut screen).await? {
        return Ok(stop);
    }
    if let Some(stop) = plain_call(core, &mut screen).await? {
        return Ok(stop);
    }
    if let Some(stop) = plain_prompt(core, &mut screen).await? {
        return Ok(stop);
    }
    plain_review(core, &mut screen).await
}

/// The stop for a step the core refused, in the core's words.
fn refused(screen: &Screen, otherwise: &str) -> LaunchReport {
    LaunchReport::Stopped {
        stop: screen.note().unwrap_or(otherwise).to_owned(),
        exit: SCREEN_STOP,
        name_taken: None,
        took_over: None,
    }
}

/// A number from a list of `count` entries, counted from one, as an index; an empty answer is
/// `empty`.
fn numbered(answer: &str, count: usize, empty: Option<usize>) -> Option<usize> {
    let answer = answer.trim();
    if answer.is_empty() {
        return empty;
    }
    answer
        .parse::<usize>()
        .ok()
        .and_then(|number| number.checked_sub(1))
        .filter(|index| *index < count)
}

async fn plain_pick(core: &Core<'_>, screen: &mut Screen) -> anyhow::Result<Option<LaunchReport>> {
    say(&format!("hylla launch, {}", Step::Pick.title()))?;
    if screen.types.is_empty() {
        return Ok(Some(stopped("no agent type is stored")));
    }
    for (at, row) in screen.types.iter().enumerate() {
        let number = at + 1;
        say(&match &row.not_startable {
            None => format!(
                "{number}. {}: start profile {}, naming rule {}",
                row.name,
                profile_label(row),
                row.naming_rule
            ),
            Some(words) => format!("{number}. {}: {words}", row.name),
        })?;
    }
    let Some(answer) = ask_line("Number of the type: ")? else {
        return Ok(Some(stopped("the input ended before a type was picked")));
    };
    let Some(index) = numbered(&answer, screen.types.len(), None) else {
        return Ok(Some(stopped(&format!(
            "{answer:?} is not a number in the list"
        ))));
    };
    screen.selected = index;
    let Next::Preview(request) = screen.pick() else {
        return Ok(Some(stopped("the type cannot be picked")));
    };
    screen.on_answer(core.preview(request).await?);
    if screen.step == Step::Pick {
        return Ok(Some(refused(screen, "the core refused the type")));
    }
    Ok(None)
}

/// Lists the start profiles, the type's own first, and picks one by its number; an empty line
/// picks the type's own.
async fn plain_profile(
    core: &Core<'_>,
    screen: &mut Screen,
) -> anyhow::Result<Option<LaunchReport>> {
    say(&format!("hylla launch, {}", Step::Profile.title()))?;
    let entries = screen.profile_entries();
    for (at, entry) in entries.iter().enumerate() {
        say(&screen.profile_line(at, entry))?;
    }
    let Some(answer) = ask_line("Number of the start profile (empty: 1, the type's own): ")? else {
        return Ok(Some(stopped(
            "the input ended before a start profile was picked",
        )));
    };
    let Some(index) = numbered(&answer, entries.len(), Some(0)) else {
        return Ok(Some(stopped(&format!(
            "{answer:?} is not a number in the list"
        ))));
    };
    screen.profile_at = index;
    if let Next::Preview(request) = screen.choose_profile() {
        screen.on_answer(core.preview(request).await?);
    }
    if screen.step == Step::Profile {
        return Ok(Some(refused(screen, "the core refused the start profile")));
    }
    Ok(None)
}

/// The forms a change takes at the call step of the plain way.
const CHANGE_FORMS: &str = "A change is one of: model [MODEL] · endpoint [URL] · set NAME=VALUE · \
                            unset NAME · use ROW COMPONENT · word ROW.WORD TEXT · add ROW \
                            COMPONENT (before row ROW; one past the last row adds at the end) · \
                            drop ROW (again puts it back) · extra WORD (one of your own words)";

/// Prints the call step: the core's line, then each field and row.
fn say_call(screen: &Screen) -> io::Result<()> {
    if let Some(note) = screen.note() {
        say(note)?;
    }
    if let Some((line, _)) = screen.core_line() {
        say(&line)?;
    }
    for item in screen.items() {
        if item != Item::NewBefore {
            say(&screen.item_line(item))?;
        }
    }
    Ok(())
}

/// Shows the call, then reads one change a line, each asked of the core, until an empty line.
/// An empty line goes on when the core reads the call, and stops with the core's words when it
/// refuses it.
async fn plain_call(core: &Core<'_>, screen: &mut Screen) -> anyhow::Result<Option<LaunchReport>> {
    say(&format!("hylla launch, {}", Step::Call.title()))?;
    say_call(screen)?;
    loop {
        let Some(line) = ask_line("Change (empty: go on; ?: the forms): ")? else {
            return Ok(Some(stopped(
                "the input ended at the call; nothing was saved or started",
            )));
        };
        if line.trim().is_empty() {
            // WHY ignored: go_on answers Stay; the step it sets says whether the core read it.
            let _ = screen.go_on();
            if screen.step == Step::Call {
                return Ok(Some(match &screen.answer {
                    Some(Answer::Refused(words)) => LaunchReport::Stopped {
                        stop: words.clone(),
                        exit: SCREEN_STOP,
                        name_taken: None,
                        took_over: None,
                    },
                    _ => stopped("the core gave no call"),
                }));
            }
            return Ok(None);
        }
        screen.note = None;
        match plain_change(screen, &line) {
            Some(Next::Preview(request)) => {
                screen.on_answer(core.preview(request).await?);
                say_call(screen)?;
            }
            Some(_) => say_call(screen)?,
            None => say(CHANGE_FORMS)?,
        }
    }
}

/// The row a plain change names by its number.
fn row_numbered(screen: &Screen, number: &str) -> Option<RowAt> {
    let rows = screen.rows();
    numbered(number, rows.len(), None).and_then(|at| rows.get(at).copied())
}

/// A plain change that names what the call does not hold: it stays, with the words why.
fn not_held(screen: &mut Screen, why: String) -> Option<Next> {
    screen.note = Some(why);
    Some(Next::Stay)
}

/// Applies one plain change, as the keys of the call step apply it; `None` when the line is in
/// no form of [`CHANGE_FORMS`].
fn plain_change(screen: &mut Screen, line: &str) -> Option<Next> {
    let line = line.trim();
    let (verb, rest) = line.split_once(' ').unwrap_or((line, ""));
    let rest = rest.trim();
    let mut two = rest.splitn(2, ' ');
    let (first, second) = (two.next().unwrap_or(""), two.next().unwrap_or("").trim());
    Some(match verb {
        "model" => screen.keep_line(LineFor::Model, rest),
        "endpoint" => screen.keep_line(LineFor::Endpoint, rest),
        "set" if rest.contains('=') => {
            if name_of(rest) == ENDPOINT_VAR {
                return Some(screen.keep_line(LineFor::Endpoint, &rest[ENDPOINT_VAR.len() + 1..]));
            }
            let at = screen
                .call
                .before
                .iter()
                .position(|word| name_of(word) == name_of(rest));
            match at {
                Some(at) => screen.keep_line(LineFor::Before(at), rest),
                None => screen.keep_line(LineFor::NewBefore, rest),
            }
        }
        "unset" if !rest.is_empty() => {
            if rest == ENDPOINT_VAR {
                return Some(screen.remove(Item::Endpoint));
            }
            let at = screen
                .call
                .before
                .iter()
                .position(|word| name_of(word) == rest);
            match at {
                Some(at) => screen.remove(Item::Before(at)),
                None => return not_held(screen, format!("the before text sets no {rest}")),
            }
        }
        "use" if !second.is_empty() => {
            let Some(row) = row_numbered(screen, first) else {
                return not_held(screen, format!("the call has no row {first}"));
            };
            match row {
                RowAt::Yours => {
                    return not_held(
                        screen,
                        format!("row {first} is your own words, no component"),
                    );
                }
                RowAt::Place(at) if screen.dropped(at) => {
                    return not_held(screen, DROPPED_ROW.to_owned());
                }
                _ => {}
            }
            screen.keep_pick(PickFor::Swap(row), Some(second.to_owned()))
        }
        "word" if !second.is_empty() => {
            let (number, word) = first.split_once('.')?;
            let Some(row) = row_numbered(screen, number) else {
                return not_held(screen, format!("the call has no row {number}"));
            };
            if let RowAt::Place(at) = row
                && screen.dropped(at)
            {
                return not_held(screen, DROPPED_ROW.to_owned());
            }
            let count = screen.row_words(row).len();
            let Some(word) = numbered(word, count, None) else {
                return not_held(screen, format!("row {number} has no word {word}"));
            };
            let RowAt::Place(at) = row else {
                // WHY ignored: open_word answers Stay; its note says why the word stays.
                let _ = screen.open_word(row, word);
                screen.edit = None;
                return Some(Next::Stay);
            };
            screen.keep_line(LineFor::Word(at, word), second)
        }
        "add" if !second.is_empty() => {
            let count = screen.rows().len();
            let add = if first.trim() == (count + 1).to_string() {
                screen.add_before(None)
            } else {
                let Some(row) = row_numbered(screen, first) else {
                    return not_held(screen, format!("the call has no row {first}"));
                };
                screen.add_before(Some(row))
            };
            screen.keep_pick(add, Some(second.to_owned()))
        }
        "drop" if !rest.is_empty() => {
            let Some(row) = row_numbered(screen, rest) else {
                return not_held(screen, format!("the call has no row {rest}"));
            };
            screen.remove(Item::Row(row))
        }
        "extra" if !rest.is_empty() => {
            screen
                .call
                .yours
                .get_or_insert_with(Vec::new)
                .push(rest.to_owned());
            screen.preview()
        }
        _ => return None,
    })
}

/// Asks the first prompt, unless the profile has no place for it, and the new agent's name on
/// one line, then the core's preview of the call. An empty name line leaves the name to the
/// naming rule; input that ends first stops.
async fn plain_prompt(
    core: &Core<'_>,
    screen: &mut Screen,
) -> anyhow::Result<Option<LaunchReport>> {
    say(&format!("hylla launch, {}", Step::Prompt.title()))?;
    if let Some(why) = &screen.prompt_skipped {
        say(&format!("The first prompt is skipped: {why}"))?;
    } else {
        say("Write the first prompt. End it with a line that holds only \".\".")?;
        let Some(text) = read_until_dot()? else {
            return Ok(Some(stopped(
                "the input ended inside the first prompt; nothing was saved or started",
            )));
        };
        screen.prompt.set(text);
    }
    screen.on_name = true;
    let rule = screen
        .picked_row()
        .map_or_else(String::new, |row| row.naming_rule.clone());
    let question = format!("Name (empty: drawn by the rule {rule}): ");
    let Some(text) = ask_line(&question)? else {
        return Ok(Some(stopped(
            "the input ended before the name; nothing was saved or started",
        )));
    };
    screen.name.set(text);
    if let Next::Preview(request) = screen.preview() {
        screen.note = None;
        screen.on_answer(core.preview(request).await?);
    }
    Ok(None)
}

/// Shows the whole call, then asks to start it, to leave, or to save it and ask again.
async fn plain_review(core: &Core<'_>, screen: &mut Screen) -> anyhow::Result<LaunchReport> {
    say(&format!("hylla launch, {}", Step::Review.title()))?;
    for row in screen
        .call_rows()
        .iter()
        .filter(|row| row.kind != Kind::Keys)
    {
        say(&row.plain())?;
    }
    if !matches!(screen.answer, Some(Answer::Call(_))) {
        return Ok(match &screen.answer {
            Some(Answer::Refused(words)) => LaunchReport::Stopped {
                stop: words.clone(),
                exit: SCREEN_STOP,
                name_taken: None,
                took_over: None,
            },
            _ => stopped("the core gave no call to start"),
        });
    }
    let mut saved = false;
    loop {
        let answer = ask_line(
            "Start it? Answer y or n, or save it: p NAME [user] as a start profile, c ROW NAME \
             [user] for the words of a row as a start component: ",
        )?;
        let answer = answer.as_deref().map_or("", str::trim);
        if matches!(answer, "y" | "yes") {
            let Next::Start(request) = screen.start() else {
                return Ok(stopped("the core gave no call to start"));
            };
            let ask = core.ask(request)?;
            return Ok(unix::start(ask).await);
        }
        let Some(next) = plain_save(screen, answer) else {
            return Ok(stopped(if saved {
                "not started; the rows saved are kept"
            } else {
                "not started; nothing was saved"
            }));
        };
        if let Next::Save(request, save) = next {
            let (answer, rows) = core.save(request, &save).await?;
            saved |= matches!(answer, SaveAnswer::Saved(_));
            screen.on_saved(answer, rows);
        }
        if let Some(note) = screen.note() {
            say(note)?;
        }
    }
}

/// The forms a save takes at the review step of the plain way.
const SAVE_FORMS: &str = "A save is one of: p NAME [user] · c ROW NAME [user]; n leaves";

/// Reads a plain save: `p NAME [user]` or `c ROW NAME [user]`, a row of the call step by its
/// number. `None` when the answer leaves: `n`, `no` or nothing. Any other answer stays with the
/// words why, so a typo at the last step keeps the launch.
fn plain_save(screen: &mut Screen, answer: &str) -> Option<Next> {
    let words: Vec<&str> = answer.split_whitespace().collect();
    let stay = |screen: &mut Screen| {
        screen.note = Some(SAVE_FORMS.to_owned());
        Some(Next::Stay)
    };
    let (kind, rest) = match words.as_slice() {
        [] | ["n" | "no"] => return None,
        ["p", rest @ ..] => (SaveKind::Profile, rest),
        ["c", row, rest @ ..] => {
            let Some(RowAt::Place(at)) = row_numbered(screen, row) else {
                screen.note = Some(format!("row {row} is not a place of the start profile"));
                return Some(Next::Stay);
            };
            (SaveKind::Component(at + 1), rest)
        }
        _ => return stay(screen),
    };
    let (name, user) = match rest {
        [name] => (*name, screen.rows.project.is_none()),
        [name, "user"] => (*name, true),
        _ => return stay(screen),
    };
    Some(screen.save(kind, name.to_owned(), user))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use hylla_runtime::{
        LaunchPreview, LaunchRows, LaunchType, PreviewProgram, RowComponent, RowProfile,
    };
    use hylla_settings::{
        CallRow, CallRowWord, CallSave, LaunchCall, LineSource, LineWord, ProfileName, RowHome,
    };
    use ratatui_core::backend::TestBackend;
    use ratatui_core::style::{Color, Style};
    use ratatui_core::terminal::Terminal;
    use ratatui_core::text::{Line, Span};
    use ratatui_crossterm::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::{
        Answer, DROPPED_ROW, LEFT, Next, Request, RowAt, SAVE_FORMS, SCREEN_STOP, SaveAnswer,
        Screen, Step, TakenStop, breaks, cursor_cell, draw, left_by_hand, plain_change, plain_save,
        row_numbered, wrap,
    };
    use crate::cmd::launch::LaunchReport;

    /// A first prompt of two lines: 17 bytes.
    const PROMPT: &str = "line one\nline two";

    /// The file the core's previews in these tests say would start.
    const PROGRAM: &str = "/fixture/bin/claude";

    /// The project the saved rows of these tests are listed for.
    const PROJECT: &str = "/fixture/project";

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn letter(letter: char) -> KeyEvent {
        key(KeyCode::Char(letter))
    }

    fn control(letter: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL)
    }

    fn typed(screen: &mut Screen, text: &str) {
        for typed in text.chars() {
            assert_eq!(screen.on_key(letter(typed)), Next::Stay);
        }
    }

    fn name(text: &str) -> ProfileName {
        ProfileName::parse(text).expect("a row name")
    }

    /// The words the core lists `no-line` with: it names no start profile.
    const NO_LINE_WORDS: &str =
        "agent type \"no-line\" names no start profile, so it has no start line";

    /// A type the core lists: with `profile`, or with no profile and `NO_LINE_WORDS`.
    fn launch_type(name: &str, profile: Option<&str>) -> LaunchType {
        LaunchType {
            name: name.to_owned(),
            profile: profile.map(str::to_owned),
            naming_rule: "{type}{n}".to_owned(),
            not_startable: profile.is_none().then(|| NO_LINE_WORDS.to_owned()),
        }
    }

    fn component(row: &str, home: RowHome, words: &[&str]) -> RowComponent {
        RowComponent {
            name: name(row),
            home,
            words: words.iter().map(|word| (*word).to_owned()).collect(),
        }
    }

    /// The saved rows the core lists: the user's `claude-code` of three places, with a before
    /// word, an endpoint and a default model, and the project's `quiet`; the components of both,
    /// and the project's `claude-plan`.
    fn rows() -> LaunchRows {
        LaunchRows {
            project: Some(PROJECT.to_owned()),
            profiles: vec![
                RowProfile {
                    name: name("claude-code"),
                    home: RowHome::User,
                    before: vec![
                        "A=1".to_owned(),
                        "ANTHROPIC_BASE_URL=https://old.example".to_owned(),
                    ],
                    model: "m-default".to_owned(),
                    places: vec![
                        name("claude-program"),
                        name("claude-name"),
                        name("claude-first-prompt"),
                    ],
                },
                RowProfile {
                    name: name("quiet"),
                    home: RowHome::Project,
                    before: Vec::new(),
                    model: String::new(),
                    places: vec![name("claude-program")],
                },
            ],
            components: vec![
                component("claude-first-prompt", RowHome::User, &["{prompt}"]),
                component("claude-name", RowHome::User, &["--name", "{name}"]),
                component(
                    "claude-plan",
                    RowHome::Project,
                    &["--permission-mode", "plan"],
                ),
                component("claude-program", RowHome::User, &["claude"]),
            ],
        }
    }

    /// `builder` and `researcher` start with a profile; `no-line` has none.
    fn screen() -> Screen {
        Screen::new(
            vec![
                launch_type("builder", Some("claude-code")),
                launch_type("no-line", None),
                launch_type("researcher", Some("claude-code")),
            ],
            rows(),
        )
    }

    /// A word from the before text when `source` is `None`, else from that component.
    fn word(source: Option<&str>, text: &str) -> LineWord {
        LineWord {
            source: source.map_or(LineSource::Before, |row| LineSource::Component(name(row))),
            text: text.to_owned(),
            changed: false,
        }
    }

    /// A row of the call the core lists: a place of the start profile, or with `place` `None`
    /// the first row an add put in, with no change marked.
    fn call_row(component: &str, home: RowHome, place: Option<usize>, words: &[&str]) -> CallRow {
        CallRow {
            component: name(component),
            home,
            place,
            added: place.is_none().then_some(0),
            swapped_from: None,
            dropped: false,
            words_given: false,
            words: words
                .iter()
                .map(|word| CallRowWord {
                    text: (*word).to_owned(),
                    changed: false,
                })
                .collect(),
        }
    }

    /// The rows of `claude-code` as saved, as the core lists them.
    fn own_rows() -> Vec<CallRow> {
        vec![
            call_row("claude-program", RowHome::User, Some(1), &["claude"]),
            call_row("claude-name", RowHome::User, Some(2), &["--name", "{name}"]),
            call_row("claude-first-prompt", RowHome::User, Some(3), &["{prompt}"]),
        ]
    }

    /// The core's preview of `builder` with `rows`: the extra words go before the first
    /// prompt's row.
    fn with_rows(rows: Vec<CallRow>) -> Answer {
        let extra_row = rows
            .iter()
            .position(|row| row.component.as_str() == "claude-first-prompt");
        Answer::Call(Box::new(LaunchPreview {
            rows,
            extra_row,
            ..call("")
        }))
    }

    /// The row the core lists for `plan` put in by a change.
    fn plan_row(place: Option<usize>) -> CallRow {
        let mut row = call_row(
            "claude-plan",
            RowHome::Project,
            place,
            &["--permission-mode", "plan"],
        );
        for word in &mut row.words {
            word.changed = true;
        }
        row
    }

    /// The call of `builder` the core shows: the before text, the program, the name pair, and
    /// the prompt last, in the word the core names. Extra words go before the prompt.
    fn call(prompt: &str) -> LaunchPreview {
        LaunchPreview {
            type_id: "type-builder".to_owned(),
            type_name: "builder".to_owned(),
            naming_rule: "{type}{n}".to_owned(),
            profile: "claude-code".to_owned(),
            profile_home: RowHome::User,
            type_profile: "claude-code".to_owned(),
            component_homes: Vec::new(),
            project: Some(PROJECT.to_owned()),
            repo_file: None,
            words: vec![
                word(None, "A=1"),
                word(Some("claude-program"), "claude"),
                word(Some("claude-name"), "--name"),
                word(Some("claude-name"), "{name}"),
                word(Some("claude-first-prompt"), prompt),
            ],
            taken_out: Vec::new(),
            rows: own_rows(),
            extra_row: Some(2),
            wrappers: 0,
            extra_at: Some(4),
            has_prompt_place: true,
            prompt_at: Some(4),
            made_at_save: vec!["name", "id"],
            made_at: vec![3],
            prompt_from_file: None,
            program: PreviewProgram::Found(PathBuf::from(PROGRAM)),
            given_name: None,
            takes_back: None,
        }
    }

    /// The call of `quiet`, whose start profile has no place for a first prompt: the program
    /// alone.
    fn call_with_no_prompt_place() -> LaunchPreview {
        LaunchPreview {
            profile: "quiet".to_owned(),
            words: vec![word(Some("claude-program"), "claude")],
            rows: vec![call_row(
                "claude-program",
                RowHome::User,
                Some(1),
                &["claude"],
            )],
            extra_row: None,
            extra_at: None,
            has_prompt_place: false,
            prompt_at: None,
            made_at: Vec::new(),
            ..call("")
        }
    }

    /// A screen at the profile step of `builder`.
    fn at_profile() -> Screen {
        let mut screen = screen();
        let asked = screen.on_key(key(KeyCode::Enter));
        assert!(matches!(asked, Next::Preview(_)), "{asked:?}");
        screen.on_answer(Answer::Call(Box::new(call(""))));
        assert_eq!(screen.step(), Step::Profile);
        screen
    }

    /// A screen at the call step of `builder` with its own profile, unchanged.
    fn at_call() -> Screen {
        let mut screen = at_profile();
        match screen.on_key(key(KeyCode::Enter)) {
            Next::Preview(request) => assert_eq!(request.call, LaunchCall::default()),
            other => panic!("expected a preview, got {other:?}"),
        }
        screen.on_answer(Answer::Call(Box::new(call(""))));
        assert_eq!(screen.step(), Step::Call);
        screen
    }

    /// The call a key at the call step asks the core to preview.
    fn asked_call(next: Next) -> LaunchCall {
        match next {
            Next::Preview(request) => request.call,
            other => panic!("expected a preview, got {other:?}"),
        }
    }

    /// Moves the call step's selection to line `at`, counted from zero: the model, the endpoint,
    /// the before word `A=1`, the line that adds a before word, then the rows.
    fn select(screen: &mut Screen, at: usize) {
        for _ in 0..10 {
            assert_eq!(screen.on_key(key(KeyCode::Up)), Next::Stay);
        }
        for _ in 0..at {
            assert_eq!(screen.on_key(key(KeyCode::Down)), Next::Stay);
        }
    }

    /// The line of the first row of the call step.
    const FIRST_ROW: usize = 4;

    /// A screen at the call step with the own word `--x` added as a row at the end.
    fn with_own_word() -> Screen {
        let mut screen = at_call();
        assert_eq!(screen.on_key(letter('a')), Next::Stay);
        assert_eq!(screen.on_key(key(KeyCode::Enter)), Next::Stay);
        assert_eq!(screen.on_paste("--x"), Next::Stay);
        match screen.on_key(key(KeyCode::Tab)) {
            Next::Preview(request) => assert_eq!(request.extra, ["--x"]),
            other => panic!("expected a preview, got {other:?}"),
        }
        screen.on_answer(Answer::Call(Box::new(call(""))));
        screen
    }

    /// A screen at the prompt step of `builder`, with the own word `--x`.
    fn at_prompt() -> Screen {
        let mut screen = with_own_word();
        assert_eq!(screen.on_key(key(KeyCode::Tab)), Next::Stay);
        assert_eq!(screen.step(), Step::Prompt);
        screen
    }

    /// A screen at the name, with `PROMPT` and the own word `--x`. Going on from the prompt
    /// asks the core nothing.
    fn at_name() -> Screen {
        let mut screen = at_prompt();
        assert_eq!(screen.on_paste(PROMPT), Next::Stay);
        assert_eq!(screen.on_key(key(KeyCode::Tab)), Next::Stay);
        assert_eq!(screen.step(), Step::Prompt);
        assert!(screen.on_name);
        screen
    }

    /// The request of `builder` with its own call, `PROMPT`, the own word `--x` and `name`.
    fn request(name: Option<&str>) -> Request {
        Request {
            type_name: "builder".to_owned(),
            call: LaunchCall::default(),
            prompt: Some(PROMPT.to_owned()),
            extra: vec!["--x".to_owned()],
            name: name.map(str::to_owned),
        }
    }

    /// A screen at the whole call, with `PROMPT`, the own word `--x` and no name, given
    /// `answer`.
    fn at_review(answer: Answer) -> Screen {
        let mut screen = at_name();
        assert_eq!(
            screen.on_key(key(KeyCode::Enter)),
            Next::Preview(request(None))
        );
        screen.on_answer(answer);
        assert_eq!(screen.step(), Step::Review);
        screen
    }

    /// The frame of `screen` at `width` by `height`, as text, one line per row.
    fn drawn(screen: &Screen, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).expect("a test terminal");
        terminal.draw(|frame| draw(screen, frame)).expect("a frame");
        let buffer = terminal.backend().buffer();
        (0..height)
            .map(|y| {
                (0..width)
                    .map(|x| buffer[(x, y)].symbol())
                    .collect::<String>()
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// The frame of `screen` at 200 by 30, with its line breaks taken out.
    fn drawn_flat(screen: &Screen) -> String {
        drawn(screen, 200, 30).replace('\n', "")
    }

    /// Each plain change form asks the core for the call its flags take: a swap, a drop, an
    /// unset, the endpoint by its field and as a before word, and adds before a place, at the
    /// end, and before a row already added, each row counted as the core lists them. A change
    /// that names a row, a word or a name the call does not hold stays and says which; a line in
    /// no form changes nothing.
    ///
    /// Red: in `CallEdit::add_before`, answer `PickFor::Add(*before, self.adds.len())` for an
    /// added row. Also red: in `plain_change`, in the `"add"` arm, compare `first` with
    /// `count.to_string()`.
    #[test]
    fn each_plain_change_form_asks_its_call() {
        let asked = |line: &str| {
            let mut screen = at_call();
            asked_call(plain_change(&mut screen, line).expect("a change form"))
        };
        assert_eq!(asked("use 2 claude-plan").uses, ["2=claude-plan"]);
        assert_eq!(asked("drop 2").drops, ["2"]);
        assert_eq!(asked("unset A").unset, ["A"]);
        assert_eq!(
            asked("unset ANTHROPIC_BASE_URL").unset,
            ["ANTHROPIC_BASE_URL"]
        );
        assert_eq!(
            asked("endpoint https://new.example").set,
            ["ANTHROPIC_BASE_URL=https://new.example"]
        );
        assert_eq!(
            asked("set ANTHROPIC_BASE_URL=https://set.example").set,
            ["ANTHROPIC_BASE_URL=https://set.example"]
        );
        assert_eq!(asked("add 2 claude-plan").adds, ["2=claude-plan"]);
        assert_eq!(asked("add 4 claude-plan").adds, ["4=claude-plan"]);

        let mut screen = at_call();
        asked_call(plain_change(&mut screen, "add 1 claude-plan").expect("an add"));
        let mut rows = own_rows();
        rows.insert(0, plan_row(None));
        screen.on_answer(with_rows(rows));
        assert_eq!(row_numbered(&screen, "1"), Some(RowAt::Added(0)));
        let call = asked_call(plain_change(&mut screen, "add 1 claude-name").expect("an add"));
        assert_eq!(call.adds, ["1=claude-name", "1=claude-plan"]);
        let mut rows = own_rows();
        let mut name_row = call_row("claude-name", RowHome::User, None, &["--name", "{name}"]);
        name_row.added = Some(0);
        let mut second = plan_row(None);
        second.added = Some(1);
        rows.splice(0..0, [name_row, second]);
        screen.on_answer(with_rows(rows));
        assert_eq!(row_numbered(&screen, "1"), Some(RowAt::Added(0)));
        assert_eq!(row_numbered(&screen, "3"), Some(RowAt::Place(0)));
        let call = asked_call(plain_change(&mut screen, "add 6 claude-plan").expect("an add"));
        assert_eq!(
            call.adds,
            ["1=claude-name", "1=claude-plan", "4=claude-plan"]
        );

        let mut screen = at_call();
        for (line, why) in [
            ("add 9 claude-plan", "the call has no row 9"),
            ("use 9 claude-plan", "the call has no row 9"),
            ("drop 0", "the call has no row 0"),
            ("word 9.1 x", "the call has no row 9"),
            ("word 2.5 x", "row 2 has no word 5"),
            ("unset NOT_SET", "the before text sets no NOT_SET"),
        ] {
            screen.note = None;
            assert_eq!(plain_change(&mut screen, line), Some(Next::Stay), "{line}");
            assert_eq!(screen.note(), Some(why), "{line}");
        }
        assert_eq!(plain_change(&mut screen, "word 2"), None);
        assert_eq!(plain_change(&mut screen, "jump 1"), None);
    }

    /// At the plain review, `n` or nothing leaves, and a save in the wrong form stays with the
    /// save forms, so a typo keeps the launch.
    ///
    /// Red: in `plain_save`, make `stay` answer `None`.
    #[test]
    fn a_plain_save_in_the_wrong_form_asks_again() {
        let mut screen = at_review(Answer::Call(Box::new(call(PROMPT))));
        assert_eq!(plain_save(&mut screen, ""), None);
        assert_eq!(plain_save(&mut screen, "n"), None);
        for answer in ["p", "p a b c", "c 2", "x"] {
            screen.note = None;
            assert_eq!(
                plain_save(&mut screen, answer),
                Some(Next::Stay),
                "{answer}"
            );
            assert_eq!(screen.note(), Some(SAVE_FORMS), "{answer}");
        }
    }

    /// A type with no start profile is listed with the core's words for why. When the core
    /// refuses it, the screen stays at the list and shows the core's words; the next key clears
    /// them. A pick asks the core with no prompt and the type's own call.
    ///
    /// Red: in `Screen::on_answer`, in the `Answer::Refused(words)` arm of the pick step,
    /// replace its body with `self.step = Step::Profile;`. Also red: in `Screen::pick_body`,
    /// delete the `if let Some(words) = &row.not_startable { .. }` that draws the core's words.
    #[test]
    fn a_type_the_core_refuses_cannot_be_picked() {
        let words = "stopped at the start line: agent type no-line names no start profile";
        let mut screen = screen();
        assert!(drawn(&screen, 80, 24).contains(NO_LINE_WORDS));
        assert_eq!(screen.on_key(letter('j')), Next::Stay);
        match screen.on_key(key(KeyCode::Enter)) {
            Next::Preview(request) => {
                assert_eq!(request.type_name, "no-line");
                assert_eq!(request.prompt, None);
                assert_eq!(request.call, LaunchCall::default());
            }
            other => panic!("expected the core to be asked about no-line, got {other:?}"),
        }
        screen.on_answer(Answer::Refused(words.to_owned()));
        assert_eq!(screen.step(), Step::Pick);
        assert_eq!(screen.note(), Some(words));
        assert!(drawn(&screen, 100, 24).contains(words));
        assert_eq!(screen.on_key(key(KeyCode::Down)), Next::Stay);
        assert_eq!(screen.note(), None);
    }

    /// Typing letters narrows the list by name, and Enter picks the one row left.
    ///
    /// Red: in `Screen::shown`, change `.contains(&filter)` to `.contains("")`.
    #[test]
    fn typing_letters_narrows_the_list() {
        let mut screen = screen();
        typed(&mut screen, "rese");
        let shown = drawn(&screen, 80, 24);
        assert!(shown.contains("researcher"), "{shown}");
        assert!(!shown.contains("builder"), "{shown}");
        match screen.on_key(key(KeyCode::Enter)) {
            Next::Preview(request) => assert_eq!(request.type_name, "researcher"),
            other => panic!("expected a preview of researcher, got {other:?}"),
        }
    }

    /// The profile step lists the type's own start profile first, then every other saved
    /// profile, each with where it was found. Picking another asks the core for the call of
    /// that profile; a profile the core refuses keeps the step, with the core's words.
    ///
    /// Red: in `Screen::profile_entries`, change `vec![(None, self.type_profile.clone())]` to
    /// `Vec::new()`. Also red: in `Screen::on_answer`, in the `Answer::Refused(words)` arm of the
    /// profile step, change `self.note = Some(words)` to `self.step = Step::Call`.
    #[test]
    fn the_profile_step_lists_the_types_own_first_and_every_saved_profile() {
        let mut screen = at_profile();
        let shown = drawn_flat(&screen);
        for line in [
            "2 of 5: pick a start profile",
            "1. claude-code, the type's own: the user's rows; components: 3",
            "2. quiet: this project's rows; components: 1",
        ] {
            assert!(shown.contains(line), "{line:?} in:\n{shown}");
        }
        assert_eq!(screen.on_key(key(KeyCode::Down)), Next::Stay);
        let asked = asked_call(screen.on_key(key(KeyCode::Enter)));
        assert_eq!(asked.profile.as_deref(), Some("quiet"));
        let words = "stopped at the start line: no start profile is named \"quiet\"";
        screen.on_answer(Answer::Refused(words.to_owned()));
        assert_eq!(screen.step(), Step::Profile);
        assert!(drawn_flat(&screen).contains(words));
        screen.on_answer(Answer::Call(Box::new(call_with_no_prompt_place())));
        assert_eq!(screen.step(), Step::Call);
        assert!(drawn_flat(&screen).contains("1. claude-program (the user's rows): claude"));
    }

    /// The call step shows the model, the endpoint and each before word as a field, then every
    /// component in order as a row with its words and where it was found, and the core's line
    /// for where the rows came from.
    ///
    /// Red: in `CallEdit::of`, change `Some((ENDPOINT_VAR, value)) =>` to
    /// `Some(("NO_SUCH_NAME", value)) =>`, so the endpoint stays a before word.
    #[test]
    fn the_call_step_shows_every_field_and_row_with_its_source() {
        let screen = at_call();
        let shown = drawn_flat(&screen);
        for line in [
            "3 of 5: the call",
            "rows for project /fixture/project",
            "model: m-default, the profile's default",
            "endpoint (ANTHROPIC_BASE_URL): https://old.example",
            "before: A=1",
            "+ a before word",
            "1. claude-program (the user's rows): claude",
            "2. claude-name (the user's rows): --name {name}",
            "3. claude-first-prompt (the user's rows): {prompt}",
        ] {
            assert!(shown.contains(line), "{line:?} in:\n{shown}");
        }
        assert!(!shown.contains("before: ANTHROPIC_BASE_URL"), "{shown}");
    }

    /// The model, the endpoint and the before words change as fields: each change asks the core
    /// for its preview with the call that change makes.
    ///
    /// Red: in `CallEdit::call`, delete the `} else if self.endpoint_was.is_some() { .. }` arm,
    /// so a cleared endpoint stays set.
    #[test]
    fn the_fields_change_the_model_the_endpoint_and_the_before_words() {
        let mut screen = at_call();
        assert_eq!(screen.on_key(key(KeyCode::Enter)), Next::Stay);
        typed(&mut screen, "m2");
        assert_eq!(
            asked_call(screen.on_key(key(KeyCode::Enter)))
                .model
                .as_deref(),
            Some("m2")
        );
        select(&mut screen, 1);
        assert_eq!(screen.on_key(key(KeyCode::Enter)), Next::Stay);
        for _ in 0.."https://old.example".len() {
            assert_eq!(screen.on_key(key(KeyCode::Backspace)), Next::Stay);
        }
        assert_eq!(screen.on_paste("https://new.example"), Next::Stay);
        let asked = asked_call(screen.on_key(key(KeyCode::Enter)));
        assert_eq!(asked.set, ["ANTHROPIC_BASE_URL=https://new.example"]);
        let asked = asked_call(screen.on_key(letter('d')));
        assert_eq!(asked.unset, ["ANTHROPIC_BASE_URL"]);
        assert!(asked.set.is_empty());

        select(&mut screen, 2);
        assert_eq!(screen.on_key(key(KeyCode::Enter)), Next::Stay);
        assert_eq!(screen.on_key(key(KeyCode::Backspace)), Next::Stay);
        assert_eq!(screen.on_key(letter('2')), Next::Stay);
        let asked = asked_call(screen.on_key(key(KeyCode::Enter)));
        assert_eq!(asked.set, ["A=2"]);
        let asked = asked_call(screen.on_key(letter('d')));
        assert_eq!(asked.unset, ["A", "ANTHROPIC_BASE_URL"]);
        select(&mut screen, 2);
        assert_eq!(screen.on_key(key(KeyCode::Enter)), Next::Stay);
        typed(&mut screen, "B=1");
        let asked = asked_call(screen.on_key(key(KeyCode::Enter)));
        assert_eq!(asked.set, ["B=1"]);
        assert!(drawn_flat(&screen).contains("before: B=1"));
        assert_eq!(asked.model.as_deref(), Some("m2"), "the model is kept");
    }

    /// A row is swapped for another saved component from the list of them, and shows the
    /// swap; swapping back to the profile's own changes nothing.
    ///
    /// Red: in `Screen::keep_pick`, change `place.used = (name != place.own).then_some(name);`
    /// to `place.used = Some(name);`.
    #[test]
    fn a_row_is_swapped_for_another_saved_component() {
        let mut screen = at_call();
        select(&mut screen, FIRST_ROW + 1);
        assert_eq!(screen.on_key(letter('s')), Next::Stay);
        let shown = drawn_flat(&screen);
        for line in [
            "Swap row 2, claude-name for a saved component:",
            "claude-plan (this project's rows): --permission-mode plan",
        ] {
            assert!(shown.contains(line), "{line:?} in:\n{shown}");
        }
        for _ in 0..2 {
            assert_eq!(screen.on_key(key(KeyCode::Down)), Next::Stay);
        }
        let asked = asked_call(screen.on_key(key(KeyCode::Enter)));
        assert_eq!(asked.uses, ["2=claude-plan"]);
        screen.on_answer(with_rows(swapped_rows()));
        assert!(drawn_flat(&screen).contains(
            "2. claude-plan (this project's rows): --permission-mode plan (swapped for this \
             launch; the profile's own is claude-name)"
        ));
        assert_eq!(screen.on_key(letter('s')), Next::Stay);
        assert_eq!(screen.on_key(key(KeyCode::Down)), Next::Stay);
        assert_eq!(
            asked_call(screen.on_key(key(KeyCode::Enter))),
            LaunchCall::default()
        );
    }

    /// The rows the core lists when `claude-plan` stands at place 2 in place of `claude-name`.
    fn swapped_rows() -> Vec<CallRow> {
        let mut rows = own_rows();
        let mut swapped = plan_row(Some(2));
        swapped.swapped_from = Some(name("claude-name"));
        rows[1] = swapped;
        rows
    }

    /// A row the person swapped and then takes out asks the core to take the place out alone,
    /// so the core is never asked to change one place twice; the swap goes with it, and a row
    /// taken out is not swapped or edited until it is put back. The plain way does the same.
    ///
    /// Red: in `Screen::remove`, delete `place.used = None;`. Also red: in `CallEdit::call`,
    /// delete the `continue;` after a dropped place.
    #[test]
    fn a_swapped_row_taken_out_asks_for_the_drop_alone() {
        let mut screen = at_call();
        select(&mut screen, FIRST_ROW + 1);
        assert_eq!(screen.on_key(letter('s')), Next::Stay);
        for _ in 0..2 {
            assert_eq!(screen.on_key(key(KeyCode::Down)), Next::Stay);
        }
        asked_call(screen.on_key(key(KeyCode::Enter)));
        screen.on_answer(with_rows(swapped_rows()));
        let asked = asked_call(screen.on_key(letter('d')));
        assert_eq!(asked.drops, ["2"]);
        assert!(asked.uses.is_empty(), "{asked:?}");
        let mut rows = own_rows();
        rows[1].dropped = true;
        screen.on_answer(with_rows(rows));
        assert!(drawn_flat(&screen).contains(
            "2. claude-name (the user's rows): --name {name} (taken out for this launch)"
        ));
        for code in [KeyCode::Char('s'), KeyCode::Enter] {
            assert_eq!(screen.on_key(key(code)), Next::Stay);
            assert!(screen.edit.is_none(), "{code:?} opens nothing");
            assert_eq!(screen.note(), Some(DROPPED_ROW));
        }
        assert_eq!(
            asked_call(screen.on_key(letter('d'))),
            LaunchCall::default()
        );

        let mut screen = at_call();
        asked_call(plain_change(&mut screen, "use 2 claude-plan").expect("a swap"));
        screen.on_answer(with_rows(swapped_rows()));
        let asked = asked_call(plain_change(&mut screen, "drop 2").expect("a drop"));
        assert_eq!(asked.drops, ["2"]);
        assert!(asked.uses.is_empty(), "{asked:?}");
        let mut rows = own_rows();
        rows[1].dropped = true;
        screen.on_answer(with_rows(rows));
        assert_eq!(
            plain_change(&mut screen, "use 2 claude-plan"),
            Some(Next::Stay)
        );
        assert_eq!(screen.note(), Some(DROPPED_ROW));
    }

    /// A word of a row is edited in place: the person picks the word, changes its text, and
    /// the call gives it for this launch. Its saved text again takes the change out.
    ///
    /// Red: in `Screen::keep_line`, change `if saved.as_deref() != Some(text.as_str()) {`
    /// to `if true {`.
    #[test]
    fn a_word_of_a_row_is_edited_in_place() {
        let mut screen = at_call();
        select(&mut screen, FIRST_ROW + 1);
        assert_eq!(screen.on_key(key(KeyCode::Enter)), Next::Stay);
        assert!(drawn_flat(&screen).contains("2. {name}"));
        assert_eq!(screen.on_key(key(KeyCode::Right)), Next::Stay);
        assert_eq!(screen.on_key(key(KeyCode::Enter)), Next::Stay);
        for _ in 0.."{name}".len() {
            assert_eq!(screen.on_key(key(KeyCode::Backspace)), Next::Stay);
        }
        typed(&mut screen, "ana");
        let asked = asked_call(screen.on_key(key(KeyCode::Enter)));
        assert_eq!(asked.words, ["2.2=ana"]);
        let mut rows = own_rows();
        rows[1].words[1] = CallRowWord {
            text: "ana".to_owned(),
            changed: true,
        };
        rows[1].words_given = true;
        screen.on_answer(with_rows(rows));
        assert!(drawn_flat(&screen).contains(
            "2. claude-name (the user's rows): --name ana (words changed for this launch)"
        ));
        assert_eq!(screen.on_key(key(KeyCode::Enter)), Next::Stay);
        assert_eq!(screen.on_key(key(KeyCode::Right)), Next::Stay);
        assert_eq!(screen.on_key(key(KeyCode::Enter)), Next::Stay);
        for _ in 0.."ana".len() {
            assert_eq!(screen.on_key(key(KeyCode::Backspace)), Next::Stay);
        }
        assert_eq!(screen.on_paste("{name}"), Next::Stay);
        assert_eq!(
            asked_call(screen.on_key(key(KeyCode::Enter))),
            LaunchCall::default()
        );
    }

    /// A row of a saved component is added before the selected row and taken out again; a
    /// place of the profile is taken out and put back. Each row shows as the core lists it. Own
    /// words are a row of their own, where the core puts them: before the first prompt.
    ///
    /// Red: in `Screen::rows`, change `rows.insert(at, RowAt::Yours);` to
    /// `rows.push(RowAt::Yours);`. Also red: in `Screen::remove`, change
    /// `place.dropped = !place.dropped;` to `place.dropped = true;`.
    #[test]
    fn rows_are_added_and_taken_out() {
        let mut screen = at_call();
        select(&mut screen, FIRST_ROW + 2);
        assert_eq!(screen.on_key(letter('a')), Next::Stay);
        let shown = drawn_flat(&screen);
        assert!(
            shown.contains("Add a row before place 3 of the start profile:"),
            "{shown}"
        );
        assert!(shown.contains("your own words"), "{shown}");
        for _ in 0..3 {
            assert_eq!(screen.on_key(key(KeyCode::Down)), Next::Stay);
        }
        let asked = asked_call(screen.on_key(key(KeyCode::Enter)));
        assert_eq!(asked.adds, ["3=claude-plan"]);
        let mut rows = own_rows();
        rows.insert(2, plan_row(None));
        screen.on_answer(with_rows(rows));
        let shown = drawn_flat(&screen);
        let added = "3. claude-plan (this project's rows): --permission-mode plan (added for this \
                     launch)";
        assert!(shown.contains(added), "{shown}");
        assert!(shown.contains("4. claude-first-prompt"), "{shown}");
        select(&mut screen, FIRST_ROW + 2);
        assert_eq!(
            asked_call(screen.on_key(letter('d'))),
            LaunchCall::default()
        );
        screen.on_answer(with_rows(own_rows()));

        select(&mut screen, FIRST_ROW);
        assert_eq!(asked_call(screen.on_key(letter('d'))).drops, ["1"]);
        let mut rows = own_rows();
        rows[0].dropped = true;
        screen.on_answer(with_rows(rows));
        assert!(drawn_flat(&screen).contains("(taken out for this launch)"));
        assert_eq!(
            asked_call(screen.on_key(key(KeyCode::Delete))),
            LaunchCall::default()
        );

        let mut screen = with_own_word();
        assert!(drawn_flat(&screen).contains("3. your own words: --x"));
        assert!(drawn_flat(&screen).contains("4. claude-first-prompt"));
        select(&mut screen, FIRST_ROW + 2);
        match screen.on_key(letter('d')) {
            Next::Preview(request) => assert!(request.extra.is_empty()),
            other => panic!("expected a preview, got {other:?}"),
        }
    }

    /// A row added at the person's own words stands before them: before the row they precede,
    /// by key and by the plain `add`.
    ///
    /// Red: in `Screen::add_before`, delete the `if row == Some(RowAt::Yours) { .. }` block.
    #[test]
    fn a_row_added_at_your_own_words_stands_before_them() {
        let mut screen = with_own_word();
        select(&mut screen, FIRST_ROW + 2);
        assert_eq!(screen.on_key(letter('a')), Next::Stay);
        // The own words are already a row, so the list starts at the saved components.
        for _ in 0..2 {
            assert_eq!(screen.on_key(key(KeyCode::Down)), Next::Stay);
        }
        assert_eq!(
            asked_call(screen.on_key(key(KeyCode::Enter))).adds,
            ["3=claude-plan"]
        );

        let mut screen = with_own_word();
        match plain_change(&mut screen, "add 3 claude-plan") {
            Some(next) => assert_eq!(asked_call(next).adds, ["3=claude-plan"]),
            None => panic!("add is a change form"),
        }
    }

    /// A new before word that sets the endpoint's name changes the endpoint field, so the call
    /// sets that name once.
    ///
    /// Red: in `Screen::keep_line`, delete the `if let LineFor::Before(_) | LineFor::NewBefore`
    /// block.
    #[test]
    fn a_before_word_for_the_endpoint_is_the_endpoint() {
        let mut screen = at_call();
        select(&mut screen, 3);
        assert_eq!(screen.on_key(key(KeyCode::Enter)), Next::Stay);
        typed(&mut screen, "ANTHROPIC_BASE_URL=https://new.example");
        let asked = asked_call(screen.on_key(key(KeyCode::Enter)));
        assert_eq!(asked.set, ["ANTHROPIC_BASE_URL=https://new.example"]);
        assert!(asked.unset.is_empty(), "{asked:?}");
        assert_eq!(screen.call.endpoint, "https://new.example");
        assert_eq!(screen.call.before, ["A=1"]);
    }

    /// A change the core refuses is not kept: the call and its rows stay as the core last read
    /// them, with the core's words, so the next change starts from a call the core reads and the
    /// step goes on.
    ///
    /// Red: in `Screen::on_answer`, in the call step, change `self.call = read;` to `{}`.
    #[test]
    fn a_change_the_core_refuses_is_not_kept() {
        let words = "stopped at the start line: the line gives no program";
        let mut screen = at_call();
        select(&mut screen, FIRST_ROW);
        assert_eq!(asked_call(screen.on_key(letter('d'))).drops, ["1"]);
        screen.on_answer(Answer::Refused(words.to_owned()));
        let shown = drawn_flat(&screen);
        assert!(
            shown.contains(&format!(
                "the core refuses that change, so the call stays as it was: {words}"
            )),
            "{shown}"
        );
        assert!(!shown.contains("(taken out for this launch)"), "{shown}");
        assert_eq!(asked_call(screen.on_key(letter('d'))).drops, ["1"]);
        screen.on_answer(Answer::Refused(words.to_owned()));
        assert_eq!(screen.on_key(key(KeyCode::Tab)), Next::Stay);
        assert_eq!(screen.step(), Step::Prompt);
    }

    /// Going back from the call step to the profile step and picking the same profile again
    /// keeps every change; another profile starts from its own call.
    ///
    /// Red: in `Screen::choose_profile`, change `if self.call_for.as_deref() != Some(name.as_str())`
    /// to `if true`.
    #[test]
    fn the_same_profile_picked_again_keeps_the_changes() {
        let mut screen = at_call();
        select(&mut screen, FIRST_ROW);
        assert_eq!(asked_call(screen.on_key(letter('d'))).drops, ["1"]);
        assert_eq!(screen.on_key(key(KeyCode::Esc)), Next::Stay);
        assert_eq!(screen.step(), Step::Profile);
        assert_eq!(asked_call(screen.on_key(key(KeyCode::Enter))).drops, ["1"]);
        let mut rows = own_rows();
        rows[0].dropped = true;
        screen.on_answer(with_rows(rows));
        assert_eq!(screen.step(), Step::Call);
        assert_eq!(screen.on_key(key(KeyCode::Esc)), Next::Stay);
        assert_eq!(screen.on_key(key(KeyCode::Down)), Next::Stay);
        let asked = asked_call(screen.on_key(key(KeyCode::Enter)));
        assert_eq!(
            asked,
            LaunchCall {
                profile: Some("quiet".to_owned()),
                ..LaunchCall::default()
            }
        );
    }

    /// Esc from the box an add of own words opened takes the empty row out again, so the add
    /// list offers own words again.
    ///
    /// Red: in `Screen::on_edit_key`, delete `self.call.yours = None;` of the Esc arm.
    #[test]
    fn esc_from_new_own_words_leaves_no_row() {
        let mut screen = at_call();
        assert_eq!(screen.on_key(letter('a')), Next::Stay);
        assert_eq!(screen.on_key(key(KeyCode::Enter)), Next::Stay);
        assert_eq!(screen.call.yours, Some(Vec::new()));
        assert_eq!(screen.on_key(key(KeyCode::Esc)), Next::Stay);
        assert_eq!(screen.call.yours, None);
        assert!(!drawn_flat(&screen).contains("your own words: no words"));
        assert_eq!(screen.on_key(letter('a')), Next::Stay);
        assert!(drawn_flat(&screen).contains("your own words: words of yours"));
    }

    /// The call step goes on only when the core reads the call; a refusal with no call the core
    /// read keeps the step, with the core's words.
    ///
    /// Red: in `Screen::go_on`, change `if matches!(self.answer, Some(Answer::Call(_))) {` to
    /// `if true {`.
    #[test]
    fn the_call_step_goes_on_only_when_the_core_reads_the_call() {
        let words = "stopped at the start line: --drop names place 9";
        let mut screen = at_call();
        screen.read_call = None;
        screen.on_answer(Answer::Refused(words.to_owned()));
        let shown = drawn_flat(&screen);
        assert!(
            shown.contains(&format!("The core refuses this call: {words}")),
            "{shown}"
        );
        assert_eq!(screen.on_key(key(KeyCode::Tab)), Next::Stay);
        assert_eq!(screen.step(), Step::Call);
        assert!(drawn_flat(&screen).contains("change it before you go on"));
        screen.on_answer(Answer::Call(Box::new(call(""))));
        assert_eq!(screen.on_key(control('d')), Next::Stay);
        assert_eq!(screen.step(), Step::Prompt);
    }

    /// Esc goes back one step from every step and leaves from the first. q leaves from the
    /// steps where a letter is not text, and is text in a box; Ctrl-C leaves from every step.
    ///
    /// Red: in `Screen::back`, change `Step::Call => {` 's `self.step = Step::Profile;` to
    /// `self.step = Step::Pick;`.
    #[test]
    fn esc_goes_back_one_step_and_q_leaves() {
        let mut walked = at_review(Answer::Call(Box::new(call(PROMPT))));
        for back_to in [
            Step::Prompt,
            Step::Prompt,
            Step::Call,
            Step::Profile,
            Step::Pick,
        ] {
            assert_eq!(walked.on_key(key(KeyCode::Esc)), Next::Stay);
            assert_eq!(walked.step(), back_to);
        }
        assert_eq!(walked.on_key(key(KeyCode::Esc)), Next::Leave);

        assert_eq!(screen().on_key(letter('q')), Next::Leave);
        assert_eq!(at_profile().on_key(letter('q')), Next::Leave);
        assert_eq!(at_call().on_key(letter('q')), Next::Leave);
        let mut review = at_review(Answer::Call(Box::new(call(PROMPT))));
        assert_eq!(review.on_key(letter('q')), Next::Leave);

        let mut prompt = at_prompt();
        assert_eq!(prompt.on_key(letter('q')), Next::Stay);
        assert_eq!(prompt.prompt_text(), "q");
        assert_eq!(prompt.on_key(control('c')), Next::Leave);

        let mut name = at_name();
        assert_eq!(name.on_key(letter('q')), Next::Stay);
        assert_eq!(name.name.text(), "q");
        assert_eq!(name.on_key(control('c')), Next::Leave);

        let mut editing = at_call();
        assert_eq!(editing.on_key(key(KeyCode::Enter)), Next::Stay);
        assert_eq!(editing.on_key(letter('q')), Next::Stay);
        assert_eq!(editing.on_key(key(KeyCode::Esc)), Next::Stay);
        assert_eq!(editing.step(), Step::Call, "Esc closes the box only");
        assert_eq!(editing.on_key(control('c')), Next::Leave);
    }

    /// A profile with no place for a prompt, as the core's preview says, skips the prompt box
    /// and shows the core's words for why; the steps keep their numbers. Esc from the name goes
    /// back to the call.
    ///
    /// Red: in `Screen::on_answer`, in the profile step, change
    /// `self.prompt_skipped = call.no_prompt_place();` to `self.prompt_skipped = None;`.
    #[test]
    fn a_profile_with_no_place_for_a_prompt_skips_the_prompt() {
        let call = call_with_no_prompt_place();
        let words = call.no_prompt_place().expect("the core's words");
        let mut screen = at_profile();
        assert!(matches!(
            screen.on_key(key(KeyCode::Enter)),
            Next::Preview(_)
        ));
        screen.on_answer(Answer::Call(Box::new(call)));
        assert_eq!(screen.on_key(key(KeyCode::Tab)), Next::Stay);
        assert_eq!(screen.step(), Step::Prompt);
        let shown = drawn_flat(&screen);
        assert!(shown.contains(&words), "{shown}");
        assert!(
            shown.contains("4 of 5: the first prompt and the name"),
            "{shown}"
        );
        assert!(!shown.contains("No prompt: it is left out."), "{shown}");
        match screen.on_key(key(KeyCode::Tab)) {
            Next::Preview(request) => assert_eq!(request.prompt, None),
            other => panic!("expected a preview, got {other:?}"),
        }
        assert_eq!(screen.on_key(key(KeyCode::Esc)), Next::Stay);
        assert_eq!(screen.step(), Step::Call);
    }

    /// A paste that holds line breaks goes into the prompt box whole, as text, and does not
    /// move on.
    ///
    /// Red: in `Screen::on_paste`, change `Step::Prompt => self.prompt.insert(&lines),` to
    /// `Step::Prompt => self.prompt.insert(&one_line),`.
    #[test]
    fn a_paste_with_line_breaks_goes_into_the_prompt_whole() {
        let mut screen = at_prompt();
        assert_eq!(screen.on_paste("one\r\ntwo\nthree"), Next::Stay);
        assert_eq!(screen.step(), Step::Prompt);
        assert_eq!(screen.prompt_text(), "one\ntwo\nthree");
    }

    /// Left, Right, Home, End, Backspace and Delete move and cut whole letters, also a letter of
    /// two bytes.
    ///
    /// Red: in `TextBox::left`, change its body to `self.cursor = self.cursor.saturating_sub(1);`,
    /// which stands inside a two-byte letter and panics on the cut.
    #[test]
    fn the_text_box_edits_on_character_boundaries() {
        let mut screen = at_prompt();
        for typed in ['a', 'é', 'b'] {
            assert_eq!(screen.on_key(letter(typed)), Next::Stay);
        }
        for code in [KeyCode::Left, KeyCode::Backspace] {
            assert_eq!(screen.on_key(key(code)), Next::Stay);
        }
        assert_eq!(screen.prompt_text(), "ab");
        assert_eq!(screen.on_key(letter('ü')), Next::Stay);
        assert_eq!(screen.prompt_text(), "aüb");
        for code in [KeyCode::Home, KeyCode::Right, KeyCode::Delete] {
            assert_eq!(screen.on_key(key(code)), Next::Stay);
        }
        assert_eq!(screen.prompt_text(), "ab");
        for code in [KeyCode::End, KeyCode::Backspace] {
            assert_eq!(screen.on_key(key(code)), Next::Stay);
        }
        assert_eq!(screen.prompt_text(), "a");
    }

    /// The whole call holds the type, its naming rule and the sentence on what the start makes,
    /// the start profile, the core's line for the program, every word with its source, the mark
    /// on a word the save makes, the own word at the place the core names, and only the first
    /// line and the size of the prompt.
    ///
    /// Red: in `Screen::call_view`, change `if extra_at == Some(at) {` to `if false {`, so
    /// the own word is not shown at its place. Also red: there, change
    /// `let prompt_at = call.prompt_at;` to `let prompt_at = None;`, so the prompt is shown
    /// whole. Also red: there, change `Row::new(Kind::Head, call.program_line()),` to
    /// `Row::new(Kind::Head, ""),`.
    #[test]
    fn the_whole_call_shows_every_word_with_its_source() {
        let screen = at_review(Answer::Call(Box::new(call(PROMPT))));
        let shown = drawn(&screen, 80, 24);
        for line in [
            "5 of 5: the whole call",
            "agent type builder",
            "naming rule {type}{n}: the name and the short id are made when you start it",
            "start profile claude-code",
            "program: /fixture/bin/claude",
            "before: A=1",
            "claude-program: claude",
            "claude-name: --name",
            "claude-name: {name}  (made when you start it)",
            "yours: --x",
            "claude-first-prompt: line one … (2 lines, 17 bytes)",
            "Enter start",
        ] {
            assert!(shown.contains(line), "{line:?} in:\n{shown}");
        }
        assert!(!shown.contains("line two"), "{shown}");
        let yours = shown.find("yours: --x").expect("the own word");
        let prompt = shown.find("claude-first-prompt").expect("the prompt");
        assert!(
            yours < prompt,
            "the own word stands before the prompt:\n{shown}"
        );
    }

    /// The mark follows the words the core lists, not the text: a word that holds `{name}` and
    /// is not listed has no mark, and a listed word has one. A program the core did not find is
    /// shown in the core's words.
    ///
    /// Red: in `Screen::call_view`, change
    /// `rows.push(word_row(word, call.made_at.contains(&at), prompt));` to
    /// `rows.push(word_row(word, word.text.contains("{name}"), prompt));`.
    #[test]
    fn the_made_mark_follows_the_words_the_core_lists() {
        let missing = "no program \"claude\" was found on the search path given";
        let mut listed = call(PROMPT);
        listed.made_at = vec![2];
        listed.program = PreviewProgram::NoProgram(missing.to_owned());
        let shown = drawn(&at_review(Answer::Call(Box::new(listed))), 100, 24);
        let program = format!("program: {missing}");
        for line in [
            "claude-name: --name  (made when you start it)",
            program.as_str(),
        ] {
            assert!(shown.contains(line), "{line:?} in:\n{shown}");
        }
        assert!(!shown.contains("{name}  (made"), "{shown}");
        assert_eq!(
            shown.matches("(made when you start it)").count(),
            1,
            "{shown}"
        );
    }

    /// A refusal by the core is drawn in the core's own words, with the way back, and Enter
    /// starts nothing; nor can it be saved.
    ///
    /// Red: in `Screen::call_rows`, change `Row::new(Kind::Word, words.clone()),` to
    /// `Row::new(Kind::Word, "refused"),`.
    #[test]
    fn a_core_refusal_is_drawn_in_its_own_words() {
        let words = "stopped at the start line: the start line names no program";
        let mut screen = at_review(Answer::Refused(words.to_owned()));
        let shown = drawn(&screen, 80, 24);
        assert!(shown.contains(words), "{shown}");
        assert!(shown.contains("Esc to go back"), "{shown}");
        assert_eq!(screen.on_key(key(KeyCode::Enter)), Next::Stay);
        assert_eq!(screen.on_key(letter('p')), Next::Stay);
        assert_eq!(screen.on_key(key(KeyCode::Enter)), Next::Stay);
    }

    /// At 60 by 16 a call longer than the body draws without a panic and marks the lines below;
    /// scrolling down marks the lines above. A long prompt draws too.
    ///
    /// Red: in `window`, delete the `if end < len { ... }` that pushes the "more below" mark.
    #[test]
    fn a_small_frame_draws_and_marks_more_below() {
        let mut long = call(PROMPT);
        let tail = long.words.split_off(2);
        long.words
            .extend((0..30).map(|n| word(Some("claude-program"), &format!("--flag-{n}"))));
        long.words.extend(tail);
        long.made_at = vec![long.words.len() - 2];
        long.extra_at = Some(long.words.len() - 1);
        long.prompt_at = long.extra_at;
        let mut screen = at_review(Answer::Call(Box::new(long)));
        let shown = drawn(&screen, 60, 16);
        assert!(shown.contains("more below"), "{shown}");
        assert!(!shown.contains("more above"), "{shown}");
        for _ in 0..5 {
            assert_eq!(screen.on_key(key(KeyCode::Down)), Next::Stay);
        }
        assert!(drawn(&screen, 60, 16).contains("more above"));

        let mut prompt = at_prompt();
        assert_eq!(
            prompt.on_paste(&"a long line of the prompt ".repeat(40)),
            Next::Stay
        );
        assert_eq!(prompt.on_paste("\n".repeat(30).as_str()), Next::Stay);
        assert!(drawn(&prompt, 60, 16).contains("more above"));
    }

    /// An empty name line asks the core with no name, so the naming rule draws it; a written
    /// name goes in the request as written. Enter, Tab and Ctrl-D each go on.
    ///
    /// Red: in `Screen::request`, change `.then(|| self.given_name().map(str::to_owned))` to
    /// `.then(|| None)`. Also red: in `Screen::given_name`, change
    /// `(!text.is_empty()).then_some(text)` to `Some(text)`.
    #[test]
    fn the_name_gives_the_written_name_or_none() {
        assert_eq!(
            at_name().on_key(key(KeyCode::Tab)),
            Next::Preview(request(None))
        );
        for go_on in [key(KeyCode::Enter), key(KeyCode::Tab), control('d')] {
            let mut screen = at_name();
            typed(&mut screen, "ana");
            assert_eq!(screen.on_key(go_on), Next::Preview(request(Some("ana"))));
        }
    }

    /// The prompt step shows its number, the prompt's sentence, the name's sentence with the type
    /// and its naming rule, and its keys.
    ///
    /// Red: in `Screen::prompt_body`, change
    /// `"The name for {type_name}. Empty: drawn by the naming rule {rule}."` to
    /// `"The name for {type_name}."`.
    #[test]
    fn the_prompt_step_shows_the_prompt_the_name_the_rule_and_the_keys() {
        let shown = drawn(&at_name(), 100, 24);
        for line in [
            "4 of 5: the first prompt and the name",
            "The first prompt for builder. The program gets it as one argument.",
            "line one",
            "The name for builder. Empty: drawn by the naming rule {type}{n}.",
            "No name given.",
            "Enter/Tab/Ctrl-D next · Esc back · Ctrl-C leave",
        ] {
            assert!(shown.contains(line), "{line:?} in:\n{shown}");
        }
    }

    /// A name the core refuses at the preview shows in the whole call's refusal view, in the
    /// core's words, and starts nothing; Esc goes back to the name with its text kept.
    ///
    /// Red: in `Screen::back`, in the `Step::Review => {` arm, change
    /// `self.step = Step::Prompt;` to `self.step = Step::Call;`.
    #[test]
    fn a_refused_name_shows_at_the_whole_call_and_esc_keeps_it() {
        let words = "stopped at the start line: \"-ana\" is not a name an agent may be given";
        let mut screen = at_name();
        assert_eq!(screen.on_paste("-ana"), Next::Stay);
        assert_eq!(
            screen.on_key(key(KeyCode::Enter)),
            Next::Preview(request(Some("-ana")))
        );
        screen.on_answer(Answer::Refused(words.to_owned()));
        assert_eq!(screen.step(), Step::Review);
        let shown = drawn(&screen, 100, 24);
        assert!(shown.contains(words), "{shown}");
        assert_eq!(screen.on_key(key(KeyCode::Enter)), Next::Stay);
        assert_eq!(screen.on_key(key(KeyCode::Esc)), Next::Stay);
        assert_eq!(screen.step(), Step::Prompt);
        assert!(screen.on_name);
        assert_eq!(screen.name.text(), "-ana");
    }

    /// Back from a whole call the core refused for its name alone, the call step shows its rows
    /// again, a change there previews without the name, and Tab goes on.
    ///
    /// Red: in `Screen::back`, delete the `if let Some(read) = self.call_read.clone() { .. }`
    /// of the `Step::Prompt => {` arm. Also red: in `Screen::request`, change
    /// `matches!(self.step, Step::Prompt | Step::Review)` to `true`.
    #[test]
    fn back_from_a_refused_name_the_call_step_works_again() {
        let words = "stopped at the start line: \"-ana\" is not a name an agent may be given";
        let mut screen = at_name();
        assert_eq!(screen.on_paste("-ana"), Next::Stay);
        assert_eq!(
            screen.on_key(key(KeyCode::Enter)),
            Next::Preview(request(Some("-ana")))
        );
        screen.on_answer(Answer::Refused(words.to_owned()));
        assert_eq!(screen.step(), Step::Review);
        for _ in 0..3 {
            assert_eq!(screen.on_key(key(KeyCode::Esc)), Next::Stay);
        }
        assert_eq!(screen.step(), Step::Call);
        let shown = drawn_flat(&screen);
        assert!(
            shown.contains("1. claude-program (the user's rows): claude"),
            "{shown}"
        );
        assert!(shown.contains("3. your own words: --x"), "{shown}");
        select(&mut screen, FIRST_ROW);
        match screen.on_key(letter('d')) {
            Next::Preview(asked) => {
                assert_eq!(asked.call.drops, ["1"]);
                assert_eq!(asked.name, None);
            }
            other => panic!("expected a preview, got {other:?}"),
        }
        screen.on_answer(with_rows(own_rows()));
        assert_eq!(screen.on_key(letter('d')), Next::Preview(request(None)));
        screen.on_answer(with_rows(own_rows()));
        assert_eq!(screen.on_key(key(KeyCode::Tab)), Next::Stay);
        assert_eq!(screen.step(), Step::Prompt);
    }

    /// A paste onto the name drops its control characters, line breaks too, and does not move
    /// on.
    ///
    /// Red: in `Screen::on_paste`, change `Step::Prompt if self.on_name => self.name.insert(&one_line),`
    /// to `Step::Prompt if self.on_name => self.name.insert(text),`.
    #[test]
    fn a_paste_onto_the_name_drops_its_line_breaks() {
        let mut screen = at_name();
        assert_eq!(screen.on_paste("an\r\na\n"), Next::Stay);
        assert_eq!(screen.step(), Step::Prompt);
        assert_eq!(screen.name.text(), "ana");
    }

    /// Esc from the name goes back to the prompt with its text kept, and the name is kept for
    /// the way back.
    ///
    /// Red: in `Screen::back`, in the `Step::Prompt => {` arm, change
    /// `self.on_name = false;` to `self.step = Step::Call;`.
    #[test]
    fn esc_from_the_name_goes_back_to_the_prompt() {
        let mut screen = at_name();
        assert_eq!(screen.on_paste("ana"), Next::Stay);
        assert_eq!(screen.on_key(key(KeyCode::Esc)), Next::Stay);
        assert_eq!(screen.step(), Step::Prompt);
        assert!(!screen.on_name);
        assert_eq!(screen.prompt_text(), PROMPT);
        assert_eq!(screen.on_key(key(KeyCode::Tab)), Next::Stay);
        assert!(screen.on_name);
        assert_eq!(screen.name.text(), "ana");
    }

    /// With a name given, the whole call shows the core's line for it in place of the naming
    /// rule.
    ///
    /// Red: in `Screen::call_view`, change `Row::new(Kind::Head, call.name_line()),` to
    /// `Row::new(Kind::Head, ""),`.
    #[test]
    fn the_whole_call_shows_the_cores_line_for_a_given_name() {
        let mut named = call(PROMPT);
        named.given_name = Some("ana".to_owned());
        let line = named.name_line();
        let mut screen = at_name();
        assert_eq!(screen.on_paste("ana"), Next::Stay);
        assert_eq!(
            screen.on_key(key(KeyCode::Enter)),
            Next::Preview(request(Some("ana")))
        );
        screen.on_answer(Answer::Call(Box::new(named)));
        let shown = drawn(&screen, 140, 24);
        assert!(shown.contains(&line), "{line:?} in:\n{shown}");
        assert!(!shown.contains("naming rule {type}{n}"), "{shown}");
    }

    /// The whole call is saved as a new start profile or as a new start component, for this
    /// project or for the user; the core's lines show after the save, and the core's new list
    /// of saved rows takes the old one's place.
    ///
    /// Red: in `Screen::on_edit_key`, in the `Edit::SaveName` arm, delete `user = !user;`. Also
    /// red: in `Screen::on_saved`, delete `self.rows = rows;`.
    #[test]
    fn the_whole_call_is_saved_as_a_profile_or_a_component() {
        let mut screen = at_review(Answer::Call(Box::new(call(PROMPT))));
        assert_eq!(screen.on_key(letter('p')), Next::Stay);
        assert!(drawn_flat(&screen).contains("The name of the new start profile:"));
        assert!(drawn_flat(&screen).contains("saved for this project"));
        typed(&mut screen, "mine");
        assert_eq!(screen.on_key(key(KeyCode::Tab)), Next::Stay);
        assert!(drawn_flat(&screen).contains("saved for you, in every project"));
        let saved = screen.on_key(key(KeyCode::Enter));
        assert_eq!(
            saved,
            Next::Save(
                request(None),
                CallSave {
                    profile: Some("mine".to_owned()),
                    user: true,
                    ..CallSave::default()
                }
            )
        );
        let line = "saved start profile \"mine\" in the user's rows";
        let mut after = rows();
        after.profiles.push(RowProfile {
            name: name("mine"),
            ..after.profiles[0].clone()
        });
        screen.on_saved(SaveAnswer::Saved(vec![line.to_owned()]), Some(after));
        assert!(drawn_flat(&screen).contains(line));
        assert!(screen.rows.profile("mine").is_some());

        assert_eq!(screen.on_key(letter('c')), Next::Stay);
        let shown = drawn_flat(&screen);
        assert!(shown.contains("row 2: claude-name"), "{shown}");
        assert_eq!(screen.on_key(key(KeyCode::Down)), Next::Stay);
        assert_eq!(screen.on_key(key(KeyCode::Enter)), Next::Stay);
        typed(&mut screen, "my-name");
        assert_eq!(
            screen.on_key(key(KeyCode::Enter)),
            Next::Save(
                request(None),
                CallSave {
                    components: vec!["2:my-name".to_owned()],
                    ..CallSave::default()
                }
            )
        );
        let words = "stopped at the save: the start component \"my-name\" is taken";
        screen.on_saved(SaveAnswer::Refused(words.to_owned()), None);
        assert!(drawn_flat(&screen).contains(words));
        assert!(screen.rows.profile("mine").is_some(), "the rows are kept");
    }

    /// The core's short words for a taken name in these tests.
    const TAKEN: &str = "the name ana is taken. Give another name.";

    /// A stop the core gives for the taken name `ana`.
    fn taken_stop() -> LaunchReport {
        LaunchReport::Stopped {
            stop: format!("stopped at the agent's record: {TAKEN}; record: none saved"),
            exit: 1,
            name_taken: Some(TAKEN.to_owned()),
            took_over: None,
        }
    }

    /// A screen whose start of `ana`, with `PROMPT` and the own word `--x`, the core stopped
    /// because the name is taken.
    fn after_a_taken_name() -> Screen {
        let mut screen = at_name();
        assert_eq!(screen.on_paste("ana"), Next::Stay);
        assert_eq!(
            screen.on_key(key(KeyCode::Enter)),
            Next::Preview(request(Some("ana")))
        );
        screen.on_answer(Answer::Call(Box::new(call(PROMPT))));
        assert_eq!(
            screen.on_key(key(KeyCode::Enter)),
            Next::Start(request(Some("ana")))
        );
        assert!(screen.on_started(taken_stop()).is_none());
        screen
    }

    /// A start the core stopped because the given name is taken opens the name again with the
    /// core's words and the name as typed. The words stay while the person edits the name, and
    /// go when the name is left, forward or back. The prompt and the own word are kept.
    ///
    /// Red: in `Screen::on_started`, change `self.step = Step::Prompt;` to
    /// `self.step = Step::Review;`. Also red: delete `self.note = Some(words);` there. Also red:
    /// in `Screen::on_prompt_key`, delete the `self.note = None;`. Also red: in `Screen::back`,
    /// delete the `self.note = None;` of the `Step::Prompt => {` arm.
    #[test]
    fn a_taken_name_opens_the_name_again_with_everything_kept() {
        let mut screen = after_a_taken_name();
        assert_eq!(screen.step(), Step::Prompt);
        assert!(screen.on_name);
        assert_eq!(screen.note(), Some(TAKEN));
        assert_eq!(screen.name.text(), "ana");
        let shown = drawn_flat(&screen);
        for line in ["4 of 5: the first prompt and the name", TAKEN] {
            assert!(shown.contains(line), "{line:?} in:\n{shown}");
        }
        assert_eq!(screen.on_key(key(KeyCode::Backspace)), Next::Stay);
        assert!(drawn_flat(&screen).contains(TAKEN));
        assert_eq!(
            screen.on_key(key(KeyCode::Enter)),
            Next::Preview(request(Some("an")))
        );
        assert_eq!(screen.note(), None);

        let mut screen = after_a_taken_name();
        assert_eq!(screen.on_key(key(KeyCode::Esc)), Next::Stay);
        assert_eq!(screen.note(), None);
        assert_eq!(screen.prompt_text(), PROMPT);
        assert_eq!(screen.on_key(key(KeyCode::Esc)), Next::Stay);
        assert_eq!(screen.step(), Step::Call);
        assert!(drawn_flat(&screen).contains("your own words: --x"));
        assert_eq!(screen.on_key(key(KeyCode::Tab)), Next::Stay);
        assert_eq!(screen.on_key(key(KeyCode::Tab)), Next::Stay);
        assert!(!drawn_flat(&screen).contains(TAKEN));
        assert_eq!(
            screen.on_key(key(KeyCode::Enter)),
            Next::Preview(request(Some("ana")))
        );
    }

    /// A start stopped for a taken name after it took that name over from a record of an earlier
    /// boot opens the name again with both of the core's lines: the name taken, then the record
    /// it ended, which stays ended.
    ///
    /// Red: in `Screen::on_started`, change
    /// `Some(line) => format!("{words} {line}"),` to `Some(_) => words,`.
    #[test]
    fn a_taken_name_after_a_take_over_says_which_record_was_ended() {
        const TOOK: &str = "this launch took over the name ana from agent record aaaaaa, of an \
                            earlier boot of this Mac, before it stopped: that record is ended \
                            and stays ended, and its conversation was lost.";
        let mut screen = at_name();
        assert_eq!(screen.on_paste("ana"), Next::Stay);
        assert_eq!(
            screen.on_key(key(KeyCode::Enter)),
            Next::Preview(request(Some("ana")))
        );
        screen.on_answer(Answer::Call(Box::new(call(PROMPT))));
        assert_eq!(
            screen.on_key(key(KeyCode::Enter)),
            Next::Start(request(Some("ana")))
        );
        let LaunchReport::Stopped { stop, exit, .. } = taken_stop() else {
            unreachable!("a stop");
        };
        let report = LaunchReport::Stopped {
            stop,
            exit,
            name_taken: Some(TAKEN.to_owned()),
            took_over: Some(TOOK.to_owned()),
        };
        assert!(screen.on_started(report).is_none());
        assert_eq!(screen.step(), Step::Prompt);
        assert!(screen.on_name);
        assert_eq!(screen.note(), Some(format!("{TAKEN} {TOOK}").as_str()));
    }

    /// A person who leaves the screen after a start that took a name over and stopped for a
    /// taken name ends with the core's take-over line in the report; leaving before any such
    /// start carries none.
    ///
    /// Red: in `left_by_hand`, give `stopped(LEFT)` for every case.
    #[test]
    fn leaving_after_a_take_over_keeps_its_line_in_the_report() {
        const TOOK: &str = "this launch took over the name ana from agent record aaaaaa, of an \
                            earlier boot of this Mac, before it stopped: that record is ended \
                            and stays ended, and its conversation was lost.";
        let left = format!("stopped: {LEFT}");
        for (case, taken, want) in [
            ("no start before", None, None),
            (
                "a taken name, no take-over",
                Some(TakenStop {
                    stop: "stopped at the agent record".to_owned(),
                    exit: 1,
                    took_over: None,
                }),
                None,
            ),
            (
                "a taken name after a take-over",
                Some(TakenStop {
                    stop: "stopped at the agent record".to_owned(),
                    exit: 1,
                    took_over: Some(TOOK.to_owned()),
                }),
                Some(TOOK),
            ),
        ] {
            let report = left_by_hand(taken);
            assert!(
                matches!(
                    &report,
                    LaunchReport::Stopped { stop, exit: SCREEN_STOP, name_taken: None, took_over }
                        if *stop == left && took_over.as_deref() == want
                ),
                "{case}: {report:?}"
            );
        }
    }

    /// A start that stopped for another reason, or that ran and ended, ends the screen with its
    /// report as the core gave it.
    ///
    /// Red: in `Screen::on_started`, change `name_taken: Some(words),` to `stop: words,`.
    #[test]
    fn a_start_stopped_for_another_reason_ends_the_screen() {
        let missing = "stopped at the program: no program \"claude\" was found";
        let mut screen = at_review(Answer::Call(Box::new(call(PROMPT))));
        let stop = LaunchReport::Stopped {
            stop: missing.to_owned(),
            exit: 1,
            name_taken: None,
            took_over: None,
        };
        let back = screen.on_started(stop);
        assert!(
            matches!(
                &back,
                Some(LaunchReport::Stopped { stop, exit: 1, name_taken: None, took_over: None }) if stop == missing
            ),
            "{back:?}"
        );
        let ended = LaunchReport::Ended {
            words: "ana ended with exit 0".to_owned(),
            name: "ana".to_owned(),
            short_id: "ab12".to_owned(),
            end: "exit 0".to_owned(),
            exit: 0,
            end_write_error: None,
        };
        let back = screen.on_started(ended);
        assert!(
            matches!(&back, Some(LaunchReport::Ended { name, exit: 0, .. }) if name == "ana"),
            "{back:?}"
        );
        assert_eq!(screen.step(), Step::Review);
        assert_eq!(screen.note(), None);
    }

    /// Esc in the list clears the filter and keeps the core's words for a refused pick.
    ///
    /// Red: in `Screen::on_key`, add `self.note = None;` as its first line.
    #[test]
    fn esc_at_the_list_keeps_the_core_s_refusal() {
        let words = "stopped at the start line: agent type no-line names no start profile";
        let mut screen = screen();
        typed(&mut screen, "no-");
        match screen.on_key(key(KeyCode::Enter)) {
            Next::Preview(request) => assert_eq!(request.type_name, "no-line"),
            other => panic!("expected the core to be asked about no-line, got {other:?}"),
        }
        screen.on_answer(Answer::Refused(words.to_owned()));
        assert_eq!(screen.note(), Some(words));
        assert_eq!(screen.on_key(key(KeyCode::Esc)), Next::Stay);
        assert_eq!(screen.step(), Step::Pick);
        assert_eq!(screen.note(), Some(words));
    }

    /// A request's `Debug` form shows no prompt, no own word and no before value.
    ///
    /// Red: in `impl std::fmt::Debug for Request`, change `.field("extra", &self.extra.len())`
    /// to `.field("extra", &self.extra)`.
    #[test]
    fn a_requests_debug_shows_no_text() {
        let mut asked = request(None);
        asked.extra = vec!["own-secretish".to_owned()];
        asked.call.set = vec!["A=set-secretish".to_owned()];
        let shown = format!("{asked:?}");
        assert!(!shown.contains("secretish"), "{shown}");
        assert!(!shown.contains("line one"), "{shown}");
    }

    /// Each line of `lines` as its text.
    fn texts(lines: &[Line<'_>]) -> Vec<String> {
        lines.iter().map(ToString::to_string).collect()
    }

    /// A line breaks at its last space that fits, and the next line starts with the next word.
    ///
    /// Red: in `breaks`, change `.find(|&at| text[at] == ' ')` to `.find(|_| false)`.
    #[test]
    fn wrap_breaks_at_a_space() {
        let lines = wrap(vec![Span::raw("one two three\tfour")], 9);
        assert_eq!(texts(&lines), ["one two", "three", "four"]);
    }

    /// A word longer than the width is cut at the width; no line is wider.
    ///
    /// Red: in `breaks`, in the `None` arm, change `rows.push(start..end)` to
    /// `rows.push(start..text.len())`.
    #[test]
    fn wrap_cuts_a_word_longer_than_the_width() {
        let lines = wrap(vec![Span::raw("ab abcdefgh c")], 4);
        assert_eq!(texts(&lines), ["ab", "abcd", "efgh", "c"]);
    }

    /// Each span keeps its own style on both sides of a break.
    ///
    /// Red: in `wrap`, change `spans[at].style` to `Style::new()`.
    #[test]
    fn wrap_keeps_styles_across_a_break() {
        let red = Style::new().fg(Color::Red);
        let blue = Style::new().fg(Color::Blue);
        let lines = wrap(
            vec![Span::styled("aa bb", red), Span::styled("cc dd", blue)],
            6,
        );
        assert_eq!(
            lines,
            [
                Line::from(vec![Span::styled("aa", red)]),
                Line::from(vec![Span::styled("bb", red), Span::styled("cc", blue)]),
                Line::from(vec![Span::styled("dd", blue)]),
            ]
        );
    }

    /// At width 1 each character is a line and the spaces it breaks at are dropped; width 0
    /// counts as 1.
    #[test]
    fn wrap_at_width_one() {
        let expected = ["a", "b", "c"];
        assert_eq!(texts(&wrap(vec![Span::raw("a bc")], 1)), expected);
        assert_eq!(texts(&wrap(vec![Span::raw("a bc")], 0)), expected);
    }

    /// Where the cursor shows for `column` in `text` wrapped at `cells`.
    fn cursor_in(text: &str, column: usize, cells: usize) -> (usize, usize) {
        let letters: Vec<char> = text.chars().collect();
        cursor_cell(&breaks(&letters, cells), column, cells)
    }

    /// On a space the wrap dropped, with room left in the row, the cursor shows one cell after
    /// the row's last letter.
    #[test]
    fn cursor_on_a_dropped_space_with_room() {
        // Rows "ab" and "cd".
        assert_eq!(cursor_in("ab cd", 2, 4), (0, 2));
    }

    /// On a space the wrap dropped after a full row, the cursor shows at the start of the next
    /// row, not over the row's last letter.
    ///
    /// Red: in `cursor_cell`, change the `else` arm to `(row, cells - 1)`.
    #[test]
    fn cursor_on_a_dropped_space_after_a_full_row() {
        // Rows "abc" and "de".
        assert_eq!(cursor_in("abc de", 3, 3), (1, 0));
    }

    /// At the end of a full last row, the cursor shows on a row one past the last, which
    /// `push_box` adds.
    #[test]
    fn cursor_at_the_end_of_a_full_last_row() {
        assert_eq!(cursor_in("abc", 3, 3), (1, 0));
        assert_eq!(cursor_in("ab cde", 6, 3), (2, 0));
    }

    /// Inside a word the cursor stands on its own letter, also where a long word was cut.
    #[test]
    fn cursor_in_the_middle_of_a_word() {
        assert_eq!(cursor_in("one two", 5, 4), (1, 1));
        assert_eq!(cursor_in("abcdefgh", 4, 4), (1, 0));
        assert_eq!(cursor_in("abc", 0, 3), (0, 0));
    }

    /// Empty input is one empty line.
    #[test]
    fn wrap_of_nothing_is_one_empty_line() {
        assert_eq!(texts(&wrap(Vec::new(), 10)), [""]);
        assert_eq!(texts(&wrap(vec![Span::raw("")], 10)), [""]);
    }
}
