//! The launch screen: `hylla launch` with no type and no name, in a terminal a person opened.
//!
//! A person picks an agent type, writes the first prompt and any extra words, gives the agent
//! a name or leaves it to the naming rule, reads the whole call, and starts it. [`Screen`] holds
//! the steps and answers each key; [`draw`] paints one frame of it. Neither touches the
//! terminal or the store, so a test drives both alone. [`run`] owns the terminal, or asks the
//! same steps as plain numbered line prompts when input or output is not a terminal, or with
//! `--plain`. What the screen shows comes from the core: its list of the stored agent types,
//! its preview of the call, and its own words for a refusal.

use std::io::{self, IsTerminal as _, Write as _};
use std::sync::Once;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use anyhow::Context as _;
use hylla_runtime::{
    LaunchAsk, LaunchPreview, LaunchType, StopSignal, TerminalSignals, launch_preview, launch_types,
};
use hylla_settings::{LineSource, LineWord, SettingsDb};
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

/// The profile column of `row`.
fn profile_label(row: &LaunchType) -> &str {
    row.profile.as_deref().unwrap_or(NO_PROFILE)
}

/// The step the screen is at.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Step {
    /// Pick an agent type.
    Pick,
    /// Write the first prompt.
    Prompt,
    /// Write the extra words.
    Extra,
    /// Give the new agent its name, or leave it empty for the naming rule.
    Name,
    /// Read the whole call, then start it.
    Call,
}

impl Step {
    /// The step's number and name.
    fn title(self) -> &'static str {
        match self {
            Self::Pick => "1 of 5: pick an agent type",
            Self::Prompt => "2 of 5: the first prompt",
            Self::Extra => "3 of 5: extra words",
            Self::Name => "4 of 5: the agent's name",
            Self::Call => "5 of 5: the whole call",
        }
    }
}

/// What a launch of the picked type is asked with.
#[derive(Clone, PartialEq, Eq)]
pub struct Request {
    /// The agent type's name.
    pub type_name: String,
    /// The first prompt; `None` leaves it out.
    pub prompt: Option<String>,
    /// The extra words, in order.
    pub extra: Vec<String>,
    /// The new agent's name; `None` leaves it to the type's naming rule.
    pub name: Option<String>,
}

/// Shows the size of the prompt and the count of extra words, never their text: a `Debug` form
/// ends up in logs. The name is shown: it is no secret.
impl std::fmt::Debug for Request {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Request")
            .field("type_name", &self.type_name)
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

/// The launch screen's state: the step, the list, the selection, the three text boxes, and the
/// core's last answer.
pub struct Screen {
    types: Vec<LaunchType>,
    filter: String,
    /// The selected row, as a place among the rows the filter shows.
    selected: usize,
    step: Step,
    /// The picked type, as an index into `types`.
    picked: Option<usize>,
    prompt: TextBox,
    /// The core's words for why the prompt step is skipped.
    prompt_skipped: Option<String>,
    extra: TextBox,
    /// The new agent's name, one line.
    name: TextBox,
    answer: Option<Answer>,
    /// The core's words for the last refused pick, or for a taken name while the Name step
    /// shows.
    note: Option<String>,
    /// The first row of the call view that is shown.
    scroll: usize,
}

impl Screen {
    /// A screen at its first step, listing `types`.
    #[must_use]
    pub fn new(types: Vec<LaunchType>) -> Self {
        Self {
            types,
            filter: String::new(),
            selected: 0,
            step: Step::Pick,
            picked: None,
            prompt: TextBox::default(),
            prompt_skipped: None,
            extra: TextBox::default(),
            name: TextBox::default(),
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

    /// The core's words for the last refused pick, or for a taken name while the Name step
    /// shows.
    #[must_use]
    pub fn note(&self) -> Option<&str> {
        self.note.as_deref()
    }

    /// Answers one key. Ctrl-C leaves from every step; Esc goes back one step, and leaves from
    /// the first.
    pub fn on_key(&mut self, key: KeyEvent) -> Next {
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        if control && key.code == KeyCode::Char('c') {
            return Next::Leave;
        }
        if key.code == KeyCode::Esc {
            return self.back();
        }
        match self.step {
            Step::Pick => self.on_pick_key(key, control),
            Step::Prompt | Step::Extra => {
                if key.code == KeyCode::Tab || (control && key.code == KeyCode::Char('d')) {
                    return self.next_step();
                }
                self.text_box().on_key(key);
                Next::Stay
            }
            Step::Name => {
                if matches!(key.code, KeyCode::Enter | KeyCode::Tab)
                    || (control && key.code == KeyCode::Char('d'))
                {
                    return self.next_step();
                }
                self.name.on_key(key);
                Next::Stay
            }
            Step::Call => self.on_call_key(key),
        }
    }

    /// Takes pasted text. In the prompt and the extra words it goes in whole, line breaks and
    /// all; in the name and in the list control characters are dropped, line breaks too. A
    /// paste never moves on; in the list it filters.
    pub fn on_paste(&mut self, text: &str) -> Next {
        match self.step {
            Step::Pick => {
                self.filter
                    .extend(text.chars().filter(|letter| !letter.is_control()));
                self.selected = 0;
                self.note = None;
            }
            Step::Prompt | Step::Extra => {
                let text = text.replace("\r\n", "\n").replace('\r', "\n");
                self.text_box().insert(&text);
            }
            Step::Name => self.name.insert(&text.replace(char::is_control, "")),
            Step::Call => {}
        }
        Next::Stay
    }

    /// Takes the core's answer to the last [`Next::Preview`]. After a pick it opens the prompt
    /// step, skips it with the core's words when the core says the type has no place for a
    /// prompt, or stays at the list with the core's words when the core refuses the type; after
    /// the name it shows the call or the refusal.
    pub fn on_answer(&mut self, answer: Answer) {
        match self.step {
            Step::Pick => match answer {
                Answer::Call(call) => {
                    self.prompt_skipped = call.no_prompt_place();
                    self.step = if self.prompt_skipped.is_some() {
                        Step::Extra
                    } else {
                        Step::Prompt
                    };
                }
                Answer::Refused(words) => {
                    self.picked = None;
                    self.note = Some(words);
                }
            },
            Step::Name => {
                self.answer = Some(answer);
                self.scroll = 0;
                self.step = Step::Call;
            }
            Step::Prompt | Step::Extra | Step::Call => {}
        }
    }

    /// Takes the report of the last [`Next::Start`]. A start the core stopped because the given
    /// name is taken opens the name step again with the core's words, every answer kept, and
    /// gives `None`: the screen goes on. Any other report ends the screen, and comes back as
    /// `Some`.
    #[must_use]
    pub fn on_started(&mut self, report: LaunchReport) -> Option<LaunchReport> {
        match report {
            LaunchReport::Stopped {
                name_taken: Some(words),
                ..
            } => {
                self.step = Step::Name;
                self.note = Some(words);
                None
            }
            other => Some(other),
        }
    }

    fn text_box(&mut self) -> &mut TextBox {
        match self.step {
            Step::Extra => &mut self.extra,
            Step::Pick | Step::Prompt | Step::Name | Step::Call => &mut self.prompt,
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

    /// Picks the selected type, and asks the core for its preview with no prompt: whether it
    /// can start the type, and whether its start profile has a place for a first prompt.
    fn pick(&mut self) -> Next {
        let Some(index) = self.shown().get(self.selected).copied() else {
            return Next::Stay;
        };
        let Some(row) = self.types.get(index) else {
            return Next::Stay;
        };
        let type_name = row.name.clone();
        self.picked = Some(index);
        self.prompt_skipped = None;
        self.answer = None;
        Next::Preview(Request {
            type_name,
            prompt: None,
            extra: Vec::new(),
            name: None,
        })
    }

    fn back(&mut self) -> Next {
        match self.step {
            Step::Pick if !self.filter.is_empty() => {
                self.filter.clear();
                self.selected = 0;
            }
            Step::Pick => return Next::Leave,
            Step::Prompt => self.step = Step::Pick,
            Step::Extra => {
                self.step = if self.prompt_skipped.is_some() {
                    Step::Pick
                } else {
                    Step::Prompt
                };
            }
            Step::Name => {
                self.note = None;
                self.step = Step::Extra;
            }
            Step::Call => self.step = Step::Name,
        }
        Next::Stay
    }

    fn next_step(&mut self) -> Next {
        match self.step {
            Step::Prompt => {
                self.step = Step::Extra;
                Next::Stay
            }
            Step::Extra => {
                self.step = Step::Name;
                Next::Stay
            }
            Step::Name => {
                self.note = None;
                self.request().map_or(Next::Stay, Next::Preview)
            }
            Step::Pick | Step::Call => Next::Stay,
        }
    }

    fn on_call_key(&mut self, key: KeyEvent) -> Next {
        match key.code {
            KeyCode::Enter => return self.start(),
            KeyCode::Char('q') => return Next::Leave,
            KeyCode::Up | KeyCode::Char('k') => self.scroll = self.scroll.saturating_sub(1),
            KeyCode::Down | KeyCode::Char('j') if self.scroll + 1 < self.call_rows().len() => {
                self.scroll += 1;
            }
            _ => {}
        }
        Next::Stay
    }

    /// Starts the call the core showed; a refused call does not start.
    fn start(&self) -> Next {
        match (&self.answer, self.request()) {
            (Some(Answer::Call(_)), Some(request)) => Next::Start(request),
            _ => Next::Stay,
        }
    }

    /// The first prompt, when one is written and the type has a place for it.
    fn prompt(&self) -> Option<&str> {
        let text = self.prompt.text();
        (self.prompt_skipped.is_none() && !text.is_empty()).then_some(text)
    }

    /// The extra words: each line of the box that is not empty.
    fn extra_words(&self) -> Vec<String> {
        self.extra
            .text()
            .split('\n')
            .filter(|word| !word.is_empty())
            .map(str::to_owned)
            .collect()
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
            prompt: self.prompt().map(str::to_owned),
            extra: self.extra_words(),
            name: self.given_name().map(str::to_owned),
        })
    }

    /// The rows of the call view: the core's call, or its refusal.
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

    /// The type, the core's lines for its name and for the program, then every word of `call` in
    /// order with its source, the extra words at their place, and the prompt, in the word the
    /// core names, as its first line and its size.
    fn call_view(&self, call: &LaunchPreview) -> Vec<Row> {
        let mut rows = vec![
            Row::new(Kind::Head, format!("agent type {}", call.type_name)),
            Row::new(Kind::Head, call.name_line()),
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
        match self.step {
            Step::Pick if self.filter.is_empty() => {
                "↑↓ j k move · Enter pick · letters filter · q/Esc leave"
            }
            Step::Pick => "↑↓ move · Enter pick · Backspace edit filter · Esc clear",
            Step::Prompt => "Enter new line · Tab/Ctrl-D next · Esc back · Ctrl-C leave",
            Step::Extra => "Enter new word · Tab/Ctrl-D next · Esc back · Ctrl-C leave",
            Step::Name => "Enter/Tab/Ctrl-D next · Esc back · Ctrl-C leave",
            Step::Call if matches!(self.answer, Some(Answer::Call(_))) => {
                "Enter start · ↑↓ scroll · Esc back · q leave"
            }
            Step::Call => "Esc back · q leave",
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
        match self.step {
            Step::Pick => self.pick_body(width),
            Step::Prompt | Step::Extra | Step::Name => self.text_body(width),
            Step::Call => {
                let mut body = Body::new();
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

    fn text_body(&self, width: usize) -> Body {
        let mut body = Body::new();
        let type_name = self.picked_row().map_or("", |row| row.name.as_str());
        let (text_box, empty) = if self.step == Step::Name {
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
            (&self.name, "No name given.")
        } else if self.step == Step::Extra {
            if let Some(why) = &self.prompt_skipped {
                body.push(
                    vec![Span::styled(
                        format!("The first prompt is skipped: {why}"),
                        accent(),
                    )],
                    width,
                );
            }
            body.push(
                vec![Span::styled(
                    "Extra words for the call, one per line. A word may hold spaces.",
                    dim(),
                )],
                width,
            );
            (&self.extra, "No extra words.")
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
            (&self.prompt, "No prompt: it is left out.")
        };
        let (cursor_line, cursor_column) = text_box.cursor_at();
        let cells = width.max(1);
        for (line_at, line) in text_box.text().split('\n').enumerate() {
            let spans = if text_box.text().is_empty() {
                vec![Span::styled(empty, dim())]
            } else {
                vec![Span::raw(line.to_owned())]
            };
            let at = body.push(spans, width);
            if line_at == cursor_line {
                let wrapped = body.lines.len() - at;
                let row = (cursor_column / cells).min(wrapped.saturating_sub(1));
                let column = (cursor_column - row * cells).min(cells - 1);
                body.anchor = Anchor::Focus(at + row);
                body.cursor = Some((at + row, column));
            }
        }
        body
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

/// `spans` cut into lines of `width` characters at most. A control character shows as a
/// space, so each character takes one cell.
fn wrap(spans: Vec<Span<'static>>, width: usize) -> Vec<Line<'static>> {
    let width = width.max(1);
    let mut lines = Vec::new();
    let mut line: Vec<Span<'static>> = Vec::new();
    let mut used = 0;
    for span in spans {
        let mut piece = String::new();
        for letter in span.content.chars() {
            if used == width {
                if !piece.is_empty() {
                    line.push(Span::styled(std::mem::take(&mut piece), span.style));
                }
                lines.push(Line::from(std::mem::take(&mut line)));
                used = 0;
            }
            piece.push(if letter.is_control() { ' ' } else { letter });
            used += 1;
        }
        if !piece.is_empty() {
            line.push(Span::styled(piece, span.style));
        }
    }
    lines.push(Line::from(line));
    lines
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
                profile: None,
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
}

/// The exit status of a stop the screen makes, or of a preview the core refused.
const SCREEN_STOP: u8 = 1;

/// A stop the screen makes, in its own words: nothing was started.
fn stopped(why: &str) -> LaunchReport {
    LaunchReport::Stopped {
        stop: format!("stopped: {why}"),
        exit: SCREEN_STOP,
        name_taken: None,
    }
}

/// Runs the launch screen over the stored agent types, and starts what the person picks. When
/// input or output is not a terminal, or with `plain`, the same steps are plain line prompts.
///
/// # Errors
/// The data root or the settings store cannot be read, the agent types cannot be listed, the
/// terminal or the standard streams cannot be used, or the core's ask cannot be built.
pub async fn run(env: &HostEnv, plain: bool) -> anyhow::Result<LaunchReport> {
    let settings = common::open_settings_db(env).await?;
    let types = launch_types(&settings)
        .await
        .context("read the agent types")?;
    let screen = Screen::new(types);
    let core = Core { env, settings };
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
/// hold the terminal: the start's own stop words when it had some, and the signal's exit status.
/// The screen does not open again after one: on a closed terminal no second signal follows, and
/// the screen's read of a key would never return.
fn left_by_signal(signal: Option<StopSignal>, taken: Option<(String, u8)>) -> Option<LaunchReport> {
    signal.map(|signal| LaunchReport::Stopped {
        stop: taken.map_or_else(|| LEFT.to_owned(), |(stop, _)| stop),
        exit: signal.exit_status(),
        name_taken: None,
    })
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
    let mut taken: Option<(String, u8)> = None;
    loop {
        if let Some(report) = left_by_signal(heard.heard(), taken.clone()) {
            return Ok(report);
        }
        let (guard, terminal) = match hold_terminal() {
            Ok(held) => held,
            Err(err) => {
                let Some((stop, exit)) = taken else {
                    return Err(err.context("open the launch screen"));
                };
                return Ok(LaunchReport::Stopped {
                    stop: format!("{stop}; the launch screen could not open again: {err:#}"),
                    exit,
                    name_taken: None,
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
            return Ok(stopped(LEFT));
        };
        let report = unix::start_after(ask, || heard.heard()).await;
        if let LaunchReport::Stopped { stop, exit, .. } = &report {
            taken = Some((stop.clone(), *exit));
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
    if let Some(stop) = plain_texts(&mut screen)? {
        return Ok(stop);
    }
    if let Some(stop) = plain_name(core, &mut screen).await? {
        return Ok(stop);
    }
    plain_call(core, &screen).await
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
    let Some(index) = answer
        .trim()
        .parse::<usize>()
        .ok()
        .and_then(|number| number.checked_sub(1))
        .filter(|index| *index < screen.types.len())
    else {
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
        return Ok(Some(LaunchReport::Stopped {
            stop: screen
                .note()
                .unwrap_or("the core refused the type")
                .to_owned(),
            exit: SCREEN_STOP,
            name_taken: None,
        }));
    }
    Ok(None)
}

fn plain_texts(screen: &mut Screen) -> anyhow::Result<Option<LaunchReport>> {
    if screen.step == Step::Prompt {
        say(&format!("hylla launch, {}", Step::Prompt.title()))?;
        say("Write the first prompt. End it with a line that holds only \".\".")?;
        let Some(text) = read_until_dot()? else {
            return Ok(Some(stopped(
                "the input ended inside the first prompt; nothing was saved or started",
            )));
        };
        screen.prompt.set(text);
        // WHY ignored: the prompt step always answers Stay; the step itself moves on.
        let _ = screen.next_step();
    } else if let Some(why) = &screen.prompt_skipped {
        say(&format!("The first prompt is skipped: {why}"))?;
    }
    say(&format!("hylla launch, {}", Step::Extra.title()))?;
    say("Write the extra words, one per line. End with a line that holds only \".\".")?;
    let Some(text) = read_until_dot()? else {
        return Ok(Some(stopped(
            "the input ended inside the extra words; nothing was saved or started",
        )));
    };
    screen.extra.set(text);
    // WHY ignored: the extra words step always answers Stay; the step itself moves on.
    let _ = screen.next_step();
    Ok(None)
}

/// Asks the new agent's name on one line, then the core's preview of the call. An empty line
/// leaves the name to the naming rule; input that ends first stops.
async fn plain_name(core: &Core<'_>, screen: &mut Screen) -> anyhow::Result<Option<LaunchReport>> {
    say(&format!("hylla launch, {}", Step::Name.title()))?;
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
    if let Next::Preview(request) = screen.next_step() {
        screen.on_answer(core.preview(request).await?);
    }
    Ok(None)
}

async fn plain_call(core: &Core<'_>, screen: &Screen) -> anyhow::Result<LaunchReport> {
    say(&format!("hylla launch, {}", Step::Call.title()))?;
    for row in screen
        .call_rows()
        .iter()
        .filter(|row| row.kind != Kind::Keys)
    {
        say(&row.plain())?;
    }
    let Next::Start(request) = screen.start() else {
        return Ok(match &screen.answer {
            Some(Answer::Refused(words)) => LaunchReport::Stopped {
                stop: words.clone(),
                exit: SCREEN_STOP,
                name_taken: None,
            },
            _ => stopped("the core gave no call to start"),
        });
    };
    let answer = ask_line("Start it? Answer y or n: ")?;
    if matches!(answer.as_deref().map(str::trim), Some("y" | "yes")) {
        let ask = core.ask(request)?;
        return Ok(unix::start(ask).await);
    }
    Ok(stopped("not started; nothing was saved"))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use hylla_runtime::{LaunchPreview, LaunchType, PreviewProgram};
    use hylla_settings::{LineSource, LineWord, ProfileName};
    use ratatui_core::backend::TestBackend;
    use ratatui_core::terminal::Terminal;
    use ratatui_crossterm::crossterm::event::{KeyCode, KeyEvent, KeyModifiers};

    use super::{Answer, Next, Request, Screen, Step, draw};
    use crate::cmd::launch::LaunchReport;

    /// A first prompt of two lines: 17 bytes.
    const PROMPT: &str = "line one\nline two";

    /// The file the core's previews in these tests say would start.
    const PROGRAM: &str = "/fixture/bin/claude";

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    fn letter(letter: char) -> KeyEvent {
        key(KeyCode::Char(letter))
    }

    fn control(letter: char) -> KeyEvent {
        KeyEvent::new(KeyCode::Char(letter), KeyModifiers::CONTROL)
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

    /// `builder` and `researcher` start with a profile; `no-line` has none.
    fn screen() -> Screen {
        Screen::new(vec![
            launch_type("builder", Some("claude-code")),
            launch_type("no-line", None),
            launch_type("researcher", Some("claude-code")),
        ])
    }

    /// A word from the before text when `source` is `None`, else from that component.
    fn word(source: Option<&str>, text: &str) -> LineWord {
        LineWord {
            source: source.map_or(LineSource::Before, |name| {
                LineSource::Component(ProfileName::parse(name).expect("a component name"))
            }),
            text: text.to_owned(),
        }
    }

    /// The call of `builder` the core shows: the before text, the program, the name pair, and
    /// the prompt last, in the word the core names. Extra words go before the prompt.
    fn call(prompt: &str) -> LaunchPreview {
        LaunchPreview {
            type_id: "type-builder".to_owned(),
            type_name: "builder".to_owned(),
            naming_rule: "{type}{n}".to_owned(),
            profile: "claude-code".to_owned(),
            type_profile: "claude-code".to_owned(),
            words: vec![
                word(None, "A=1"),
                word(Some("claude-program"), "claude"),
                word(Some("claude-name"), "--name"),
                word(Some("claude-name"), "{name}"),
                word(Some("claude-first-prompt"), prompt),
            ],
            wrappers: 0,
            extra_at: Some(4),
            has_prompt_place: true,
            prompt_at: Some(4),
            made_at_save: vec!["name", "id"],
            made_at: vec![3],
            prompt_from_file: None,
            program: PreviewProgram::Found(PathBuf::from(PROGRAM)),
            given_name: None,
        }
    }

    /// The call of `quiet`, whose start profile has no place for a first prompt: the program
    /// alone.
    fn call_with_no_prompt_place() -> LaunchPreview {
        LaunchPreview {
            type_id: "type-quiet".to_owned(),
            type_name: "quiet".to_owned(),
            naming_rule: "{type}{n}".to_owned(),
            profile: "quiet".to_owned(),
            type_profile: "quiet".to_owned(),
            words: vec![word(Some("claude-program"), "claude")],
            wrappers: 0,
            extra_at: None,
            has_prompt_place: false,
            prompt_at: None,
            made_at_save: vec!["name", "id"],
            made_at: Vec::new(),
            prompt_from_file: None,
            program: PreviewProgram::Found(PathBuf::from(PROGRAM)),
            given_name: None,
        }
    }

    /// A screen at the prompt step of `builder`.
    fn at_prompt() -> Screen {
        let mut screen = screen();
        let asked = screen.on_key(key(KeyCode::Enter));
        assert!(matches!(asked, Next::Preview(_)), "{asked:?}");
        screen.on_answer(Answer::Call(Box::new(call(""))));
        assert_eq!(screen.step(), Step::Prompt);
        screen
    }

    /// A screen at the name step, with `PROMPT` and the extra word `--x`. Going on from the
    /// extra words asks the core nothing.
    fn at_name() -> Screen {
        let mut screen = at_prompt();
        assert_eq!(screen.on_paste(PROMPT), Next::Stay);
        assert_eq!(screen.on_key(key(KeyCode::Tab)), Next::Stay);
        assert_eq!(screen.step(), Step::Extra);
        assert_eq!(screen.on_paste("--x"), Next::Stay);
        assert_eq!(screen.on_key(control('d')), Next::Stay);
        assert_eq!(screen.step(), Step::Name);
        screen
    }

    /// The request of `builder` with `PROMPT`, the extra word `--x` and `name`.
    fn request(name: Option<&str>) -> Request {
        Request {
            type_name: "builder".to_owned(),
            prompt: Some(PROMPT.to_owned()),
            extra: vec!["--x".to_owned()],
            name: name.map(str::to_owned),
        }
    }

    /// A screen at the call step, with `PROMPT`, the extra word `--x` and no name, given
    /// `answer`.
    fn at_call(answer: Answer) -> Screen {
        let mut screen = at_name();
        assert_eq!(
            screen.on_key(key(KeyCode::Enter)),
            Next::Preview(request(None))
        );
        screen.on_answer(answer);
        assert_eq!(screen.step(), Step::Call);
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

    /// A type with no start profile is listed with the core's words for why. When the core
    /// refuses it, the screen stays at the list and shows the core's words; the next key clears
    /// them. A pick asks the core with no prompt.
    ///
    /// Red: in `Screen::on_answer`, in the `Answer::Refused(words)` arm of the pick step,
    /// replace its body with `self.step = Step::Prompt;`. Also red: in `Screen::pick_body`,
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
        for typed in "rese".chars() {
            assert_eq!(screen.on_key(letter(typed)), Next::Stay);
        }
        let shown = drawn(&screen, 80, 24);
        assert!(shown.contains("researcher"), "{shown}");
        assert!(!shown.contains("builder"), "{shown}");
        match screen.on_key(key(KeyCode::Enter)) {
            Next::Preview(request) => assert_eq!(request.type_name, "researcher"),
            other => panic!("expected a preview of researcher, got {other:?}"),
        }
    }

    /// Esc goes back one step from every step and leaves from the first. q leaves from the
    /// steps where a letter is not text, and is text in a box; Ctrl-C leaves from every step.
    ///
    /// Red: in `Screen::back`, change `Step::Call => self.step = Step::Name,` to
    /// `Step::Call => return Next::Leave,`.
    #[test]
    fn esc_goes_back_one_step_and_q_leaves() {
        let mut walked = at_call(Answer::Call(Box::new(call(PROMPT))));
        for back_to in [Step::Name, Step::Extra, Step::Prompt, Step::Pick] {
            assert_eq!(walked.on_key(key(KeyCode::Esc)), Next::Stay);
            assert_eq!(walked.step(), back_to);
        }
        assert_eq!(walked.on_key(key(KeyCode::Esc)), Next::Leave);

        assert_eq!(screen().on_key(letter('q')), Next::Leave);
        let mut call_step = at_call(Answer::Call(Box::new(call(PROMPT))));
        assert_eq!(call_step.on_key(letter('q')), Next::Leave);

        let mut prompt = at_prompt();
        assert_eq!(prompt.on_key(letter('q')), Next::Stay);
        assert_eq!(prompt.prompt_text(), "q");
        assert_eq!(prompt.on_key(control('c')), Next::Leave);

        let mut extra = at_prompt();
        assert_eq!(extra.on_key(key(KeyCode::Tab)), Next::Stay);
        assert_eq!(extra.step(), Step::Extra);
        assert_eq!(extra.on_key(control('c')), Next::Leave);

        let mut name = at_name();
        assert_eq!(name.on_key(letter('q')), Next::Stay);
        assert_eq!(name.name.text(), "q");
        assert_eq!(name.on_key(control('c')), Next::Leave);
    }

    /// A type whose start profile has no place for a prompt, as the core's preview says, skips
    /// the prompt step and shows the core's words for why; the steps keep their numbers. Esc
    /// from the extra words goes back to the list.
    ///
    /// Red: in `Screen::on_answer`, change `self.prompt_skipped = call.no_prompt_place();` to
    /// `self.prompt_skipped = None;`.
    #[test]
    fn a_profile_with_no_place_for_a_prompt_skips_the_prompt_step() {
        let call = call_with_no_prompt_place();
        let words = call.no_prompt_place().expect("the core's words");
        let mut screen = screen();
        assert!(matches!(
            screen.on_key(key(KeyCode::Enter)),
            Next::Preview(_)
        ));
        screen.on_answer(Answer::Call(Box::new(call)));
        assert_eq!(screen.step(), Step::Extra);
        let shown = drawn(&screen, 200, 24);
        assert!(shown.contains(&words), "{shown}");
        assert!(shown.contains("3 of 5: extra words"), "{shown}");
        assert_eq!(screen.on_key(key(KeyCode::Tab)), Next::Stay);
        assert_eq!(screen.step(), Step::Name);
        match screen.on_key(key(KeyCode::Tab)) {
            Next::Preview(request) => assert_eq!(request.prompt, None),
            other => panic!("expected a preview, got {other:?}"),
        }
        for back_to in [Step::Extra, Step::Pick] {
            assert_eq!(screen.on_key(key(KeyCode::Esc)), Next::Stay);
            assert_eq!(screen.step(), back_to);
        }
    }

    /// A paste that holds line breaks goes into the prompt box whole, as text, and does not
    /// move on.
    ///
    /// Red: in `Screen::on_paste`, change `self.text_box().insert(&text);` to
    /// `return self.next_step();`.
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

    /// The call frame holds the type, its naming rule and the sentence on what the start makes,
    /// the core's line for the program, every word with its source, the mark on a word the save
    /// makes, the extra word at the place the core names, and only the first line and the size
    /// of the prompt.
    ///
    /// Red: in `Screen::call_view`, change `if extra_at == Some(at) {` to `if false {`, so
    /// the extra word is not shown at its place. Also red: there, change
    /// `let prompt_at = call.prompt_at;` to `let prompt_at = None;`, so the prompt is shown
    /// whole. Also red: there, change `Row::new(Kind::Head, call.program_line()),` to
    /// `Row::new(Kind::Head, ""),`.
    #[test]
    fn the_call_frame_shows_every_word_with_its_source() {
        let screen = at_call(Answer::Call(Box::new(call(PROMPT))));
        let shown = drawn(&screen, 80, 24);
        for line in [
            "5 of 5: the whole call",
            "agent type builder",
            "naming rule {type}{n}: the name and the short id are made when you start it",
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
        let yours = shown.find("yours: --x").expect("the extra word");
        let prompt = shown.find("claude-first-prompt").expect("the prompt");
        assert!(
            yours < prompt,
            "the extra word stands before the prompt:\n{shown}"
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
        let shown = drawn(&at_call(Answer::Call(Box::new(listed))), 100, 24);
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
    /// starts nothing.
    ///
    /// Red: in `Screen::call_rows`, change `Row::new(Kind::Word, words.clone()),` to
    /// `Row::new(Kind::Word, "refused"),`.
    #[test]
    fn a_core_refusal_is_drawn_in_its_own_words() {
        let words = "stopped at the start line: the start line names no program";
        let mut screen = at_call(Answer::Refused(words.to_owned()));
        let shown = drawn(&screen, 80, 24);
        assert!(shown.contains(words), "{shown}");
        assert!(shown.contains("Esc to go back"), "{shown}");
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
        let mut screen = at_call(Answer::Call(Box::new(long)));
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
    /// Red: in `Screen::request`, change `name: self.given_name().map(str::to_owned),` to
    /// `name: None,`. Also red: in `Screen::given_name`, change
    /// `(!text.is_empty()).then_some(text)` to `Some(text)`.
    #[test]
    fn the_name_step_gives_the_written_name_or_none() {
        assert_eq!(
            at_name().on_key(key(KeyCode::Tab)),
            Next::Preview(request(None))
        );
        for go_on in [key(KeyCode::Enter), key(KeyCode::Tab), control('d')] {
            let mut screen = at_name();
            for typed in "ana".chars() {
                assert_eq!(screen.on_key(letter(typed)), Next::Stay);
            }
            assert_eq!(screen.on_key(go_on), Next::Preview(request(Some("ana"))));
        }
    }

    /// The name frame shows its step, the sentence with the type and its naming rule, and its
    /// keys.
    ///
    /// Red: in `Screen::text_body`, change
    /// `"The name for {type_name}. Empty: drawn by the naming rule {rule}."` to
    /// `"The name for {type_name}."`.
    #[test]
    fn the_name_frame_shows_the_type_the_rule_and_the_keys() {
        let shown = drawn(&at_name(), 100, 24);
        for line in [
            "4 of 5: the agent's name",
            "The name for builder. Empty: drawn by the naming rule {type}{n}.",
            "No name given.",
            "Enter/Tab/Ctrl-D next · Esc back · Ctrl-C leave",
        ] {
            assert!(shown.contains(line), "{line:?} in:\n{shown}");
        }
    }

    /// A name the core refuses at the preview shows in the call step's refusal view, in the
    /// core's words, and starts nothing; Esc goes back to the name with its text kept.
    ///
    /// Red: in `Screen::back`, change `Step::Call => self.step = Step::Name,` to
    /// `Step::Call => self.step = Step::Extra,`.
    #[test]
    fn a_refused_name_shows_at_the_call_and_esc_keeps_it() {
        let words = "stopped at the start line: \"-ana\" is not a name an agent may be given";
        let mut screen = at_name();
        assert_eq!(screen.on_paste("-ana"), Next::Stay);
        assert_eq!(
            screen.on_key(key(KeyCode::Enter)),
            Next::Preview(request(Some("-ana")))
        );
        screen.on_answer(Answer::Refused(words.to_owned()));
        assert_eq!(screen.step(), Step::Call);
        let shown = drawn(&screen, 100, 24);
        assert!(shown.contains(words), "{shown}");
        assert_eq!(screen.on_key(key(KeyCode::Enter)), Next::Stay);
        assert_eq!(screen.on_key(key(KeyCode::Esc)), Next::Stay);
        assert_eq!(screen.step(), Step::Name);
        assert_eq!(screen.name.text(), "-ana");
    }

    /// A paste onto the name drops its control characters, line breaks too, and does not move
    /// on.
    ///
    /// Red: in `Screen::on_paste`, change
    /// `Step::Name => self.name.insert(&text.replace(char::is_control, "")),` to
    /// `Step::Name => self.name.insert(text),`.
    #[test]
    fn a_paste_onto_the_name_drops_its_line_breaks() {
        let mut screen = at_name();
        assert_eq!(screen.on_paste("an\r\na\n"), Next::Stay);
        assert_eq!(screen.step(), Step::Name);
        assert_eq!(screen.name.text(), "ana");
    }

    /// Esc from the name goes back to the extra words with their text kept, and the name is
    /// kept for the way back.
    ///
    /// Red: in `Screen::back`'s `Step::Name => {` arm, change `self.step = Step::Extra;` to
    /// `self.step = Step::Prompt;`.
    #[test]
    fn esc_from_the_name_goes_back_to_the_extra_words() {
        let mut screen = at_name();
        assert_eq!(screen.on_paste("ana"), Next::Stay);
        assert_eq!(screen.on_key(key(KeyCode::Esc)), Next::Stay);
        assert_eq!(screen.step(), Step::Extra);
        assert_eq!(screen.extra.text(), "--x");
        assert_eq!(screen.on_key(key(KeyCode::Tab)), Next::Stay);
        assert_eq!(screen.step(), Step::Name);
        assert_eq!(screen.name.text(), "ana");
    }

    /// With a name given, the call frame shows the core's line for it in place of the naming
    /// rule.
    ///
    /// Red: in `Screen::call_view`, change `Row::new(Kind::Head, call.name_line()),` to
    /// `Row::new(Kind::Head, ""),`.
    #[test]
    fn the_call_frame_shows_the_cores_line_for_a_given_name() {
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

    /// The core's short words for a taken name in these tests.
    const TAKEN: &str = "the name ana is taken. Give another name.";

    /// A stop the core gives for the taken name `ana`.
    fn taken_stop() -> LaunchReport {
        LaunchReport::Stopped {
            stop: format!("stopped at the agent's record: {TAKEN}; record: none saved"),
            exit: 1,
            name_taken: Some(TAKEN.to_owned()),
        }
    }

    /// A screen whose start of `ana`, with `PROMPT` and the extra word `--x`, the core stopped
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

    /// The frame of `screen` at 200 by 24, with its line breaks taken out.
    fn drawn_flat(screen: &Screen) -> String {
        drawn(screen, 200, 24).replace('\n', "")
    }

    /// A start the core stopped because the given name is taken opens the name step again with
    /// the core's words and the name as typed. The words stay while the person edits the name,
    /// and go when the step is left, forward or back. The prompt and the extra words are kept.
    ///
    /// Red: in `Screen::on_started`, change `self.step = Step::Name;` to
    /// `self.step = Step::Call;`. Also red: delete `self.note = Some(words);` there. Also red:
    /// in `Screen::on_key`, add `self.note = None;` as the first line of the `Step::Name => {`
    /// arm, so Backspace wipes the words. Also red: in `Screen::next_step`, delete the
    /// `self.note = None;` of the `Step::Name => {` arm. Also red: in `Screen::back`, delete
    /// the `self.note = None;` of the `Step::Name => {` arm. Also red: in `Screen::text_body`,
    /// change `body.push(vec![Span::styled(taken.clone(), accent())], width);` to
    /// `let _ = taken;`.
    #[test]
    fn a_taken_name_opens_the_name_step_again_with_everything_kept() {
        let mut screen = after_a_taken_name();
        assert_eq!(screen.step(), Step::Name);
        assert_eq!(screen.note(), Some(TAKEN));
        assert_eq!(screen.name.text(), "ana");
        let shown = drawn_flat(&screen);
        for line in ["4 of 5: the agent's name", TAKEN] {
            assert!(shown.contains(line), "{line:?} in:\n{shown}");
        }
        assert_eq!(screen.on_key(key(KeyCode::Backspace)), Next::Stay);
        let shown = drawn_flat(&screen);
        assert!(shown.contains(TAKEN), "{shown}");
        assert_eq!(
            screen.on_key(key(KeyCode::Enter)),
            Next::Preview(request(Some("an")))
        );
        assert_eq!(screen.note(), None);

        let mut screen = after_a_taken_name();
        assert_eq!(screen.on_key(key(KeyCode::Esc)), Next::Stay);
        assert_eq!(screen.step(), Step::Extra);
        assert!(drawn_flat(&screen).contains("--x"));
        assert_eq!(screen.on_key(key(KeyCode::Esc)), Next::Stay);
        assert_eq!(screen.step(), Step::Prompt);
        assert_eq!(screen.prompt_text(), PROMPT);
        for _ in 0..2 {
            assert_eq!(screen.on_key(key(KeyCode::Tab)), Next::Stay);
        }
        assert_eq!(screen.step(), Step::Name);
        assert_eq!(screen.note(), None);
        assert!(!drawn_flat(&screen).contains(TAKEN));
        assert_eq!(
            screen.on_key(key(KeyCode::Enter)),
            Next::Preview(request(Some("ana")))
        );
    }

    /// A start that stopped for another reason, or that ran and ended, ends the screen with its
    /// report as the core gave it.
    ///
    /// Red: in `Screen::on_started`, change `name_taken: Some(words),` to `stop: words,`.
    #[test]
    fn a_start_stopped_for_another_reason_ends_the_screen() {
        let missing = "stopped at the program: no program \"claude\" was found";
        let mut screen = at_call(Answer::Call(Box::new(call(PROMPT))));
        let stop = LaunchReport::Stopped {
            stop: missing.to_owned(),
            exit: 1,
            name_taken: None,
        };
        let back = screen.on_started(stop);
        assert!(
            matches!(
                &back,
                Some(LaunchReport::Stopped { stop, exit: 1, name_taken: None }) if stop == missing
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
        assert_eq!(screen.step(), Step::Call);
        assert_eq!(screen.note(), None);
    }

    /// Esc in the list clears the filter and keeps the core's words for a refused pick.
    ///
    /// Red: in `Screen::on_key`, add `self.note = None;` as its first line.
    #[test]
    fn esc_at_the_list_keeps_the_core_s_refusal() {
        let words = "stopped at the start line: agent type no-line names no start profile";
        let mut screen = screen();
        for typed in "no-".chars() {
            assert_eq!(screen.on_key(letter(typed)), Next::Stay);
        }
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
}
