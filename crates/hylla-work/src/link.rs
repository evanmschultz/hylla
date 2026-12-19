//! A file a link points at, pinned so the link always shows the bytes it was
//! made on.
//!
//! A file committed in the project's repository is pinned to that commit and
//! read from the commit's own tree, never from disk. A file with no commit to
//! pin to is pinned by its size and SHA-256, and a later change makes the read
//! refuse rather than show other lines. A file outside the project is copied
//! in first, as attaching already does.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use camino::{Utf8Path, Utf8PathBuf};
use hylla_ingest::{CheckedOut, PinnedGitError};
use hylla_model::NodeId;
use hylla_settings::{BoardNames, FileTrust, SettingsDb};
use serde::{Deserialize, Serialize};
use uuid::Uuid;

use crate::new_file::{self, NewFileError};
use crate::{AttachPolicy, AttachmentFile, WorkError, WorkGraph, WorkNode, WorkNodeKind};

/// One link an item carries beside its text. The text shows `[label](./ref/<key>)`; what the key
/// points at is said here and only here. The keys must match the references in the text.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Link {
    /// Unique within the item; the text's `./ref/<key>` names it.
    pub key: String,
    /// What it points at.
    pub target: LinkTarget,
}

/// What a link points at, always by id: a person by the id their name meant
/// when the link was made, never by a name that may later mean someone else.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum LinkTarget {
    /// A board card.
    Card {
        /// The card's work-graph id.
        id: NodeId,
    },
    /// A comment, question, answer or outcome, and the card it is on, so the
    /// link names both as a line link names its file.
    Comment {
        /// The entry's work-graph id.
        id: NodeId,
        /// The card the entry is on; absent on a link stored before links
        /// named it.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        card: Option<NodeId>,
    },
    /// A file, through the attachment that pins it.
    File {
        /// The attachment's work-graph id; its record holds the pin.
        attachment: NodeId,
        /// The lines linked; absent for the whole file.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        lines: Option<LineRange>,
    },
    /// A person or an agent already on the card.
    Person {
        /// Their board identity.
        id: Uuid,
    },
}

/// What a writer asks an item to link, before the write resolves it.
#[derive(Debug, Clone)]
pub struct NewLink {
    /// As [`Link::key`].
    pub key: String,
    /// What it points at.
    pub target: NewLinkTarget,
}

/// [`LinkTarget`] as a writer gives it: a file as resolved by [`pin_file`],
/// which the write attaches, or finds already attached to the card.
#[derive(Debug, Clone)]
pub enum NewLinkTarget {
    /// A board card, by id.
    Card(NodeId),
    /// A comment, question, answer or outcome, by id.
    Comment(NodeId),
    /// A pinned file and the lines linked; `None` for the whole file.
    File {
        /// The file, pinned; boxed, as its record is far larger than an id.
        pinned: Box<PinnedFile>,
        /// The lines.
        lines: Option<LineRange>,
    },
    /// A person or an agent, by board identity.
    Person(Uuid),
}

impl NewLinkTarget {
    /// A person target from the text form of their board identity.
    ///
    /// # Errors
    /// [`LinkError::NotAnIdentity`] for text that is not a UUID.
    pub fn person(id: &str) -> Result<Self, LinkError> {
        Uuid::parse_str(id)
            .map(Self::Person)
            .map_err(|e| LinkError::NotAnIdentity {
                id: id.to_owned(),
                reason: e.to_string(),
            })
    }
}

/// The links an item is written with, and the board's names read when the
/// write began, which say who is on the card.
#[derive(Debug, Clone, Default)]
pub struct ItemLinks {
    /// The links, in the order written.
    pub links: Vec<NewLink>,
    /// Every name the board knows.
    pub names: BoardNames,
}

impl ItemLinks {
    /// No links.
    #[must_use]
    pub fn none() -> Self {
        Self::default()
    }
}

/// The board identity a mention of `name` links by: the id the name writes
/// under now, through its alias. The person, and a declared default
/// recipient, that has never bound a session or written has none yet; one is
/// made and kept for them now, the one their first write would keep, so a
/// mention can name them by id. `None` for any other name with no id: it
/// names no one this board can mention.
///
/// # Errors
/// A `settings.db` read or write failure.
pub async fn mention_id(
    settings: &SettingsDb,
    names: &BoardNames,
    name: &str,
) -> Result<Option<Uuid>, hylla_settings::SettingsError> {
    let current = names.current(name);
    let id = match names.id_of(current) {
        Some(id) => Some(id.to_owned()),
        None => {
            let defaults = settings
                .board_recipients()
                .await?
                .map(|r| r.default)
                .unwrap_or_default();
            let may_mint =
                current == crate::DEVELOPER || defaults.iter().any(|d| names.current(d) == current);
            if may_mint {
                Some(
                    settings
                        .board_author_id(current, &Uuid::new_v4().to_string())
                        .await?,
                )
            } else {
                None
            }
        }
    };
    Ok(id.and_then(|id| Uuid::parse_str(&id).ok()))
}

/// The longest key a link may have.
pub const LINK_KEY_MAX_CHARS: usize = 64;

/// Why `key` cannot name a link: the text's `./ref/<key>` must read back as
/// exactly this key, so only ASCII letters, digits, `-` and `_` are taken.
fn key_refusal(key: &str) -> Option<String> {
    if key.is_empty() || key.len() > LINK_KEY_MAX_CHARS {
        return Some(format!("it must be 1 to {LINK_KEY_MAX_CHARS} characters"));
    }
    key.chars()
        .find(|c| !(c.is_ascii_alphanumeric() || *c == '-' || *c == '_'))
        .map(|c| format!("{c:?} is not an ASCII letter, digit, '-' or '_'"))
}

/// Refuses a key the text could not name, or one used twice in one item.
///
/// # Errors
/// [`LinkError::BadKey`] or [`LinkError::DuplicateKey`] for the first one.
pub fn check_link_keys<'a>(keys: impl IntoIterator<Item = &'a str>) -> Result<(), LinkError> {
    let mut seen = BTreeSet::new();
    for key in keys {
        if let Some(reason) = key_refusal(key) {
            return Err(LinkError::BadKey {
                key: key.to_owned(),
                reason,
            });
        }
        if !seen.insert(key) {
            return Err(LinkError::DuplicateKey {
                key: key.to_owned(),
            });
        }
    }
    Ok(())
}

/// The links of `stored` that stay when the keys in `remove` go and links under the keys in
/// `add` join, each exactly as stored. A key to remove must be held, a key to add must not
/// stay held, and no key to remove may be named twice. A caller checks a change by key with
/// this before anything is resolved or written.
///
/// # Errors
/// [`LinkError::KeyUnknown`], [`LinkError::KeyTaken`] or [`LinkError::DuplicateKey`] for the
/// first key that fails.
pub fn links_kept_by_key<'a>(
    stored: &[Link],
    add: impl IntoIterator<Item = &'a str>,
    remove: &[String],
) -> Result<Vec<Link>, LinkError> {
    let mut named = BTreeSet::new();
    for key in remove {
        if !named.insert(key.as_str()) {
            return Err(LinkError::DuplicateKey { key: key.clone() });
        }
        if !stored.iter().any(|link| link.key == *key) {
            return Err(LinkError::KeyUnknown { key: key.clone() });
        }
    }
    let kept: Vec<Link> = stored
        .iter()
        .filter(|link| !named.contains(link.key.as_str()))
        .cloned()
        .collect();
    for key in add {
        if kept.iter().any(|k| k.key == key) {
            return Err(LinkError::KeyTaken {
                key: key.to_owned(),
            });
        }
    }
    Ok(kept)
}

/// An item's Markdown as the words a reader sees it render to, on one line:
/// for what cannot render it, such as a refusal or a push. A link or a
/// picture is its own words; its address is never said, because a link's
/// `./ref/<key>` means nothing to a person. The app says text the same way
/// (`app/src/modules/markdown/plainWords.ts`).
#[must_use]
pub fn plain_words(text: &str) -> String {
    let linked = links_as_labels(text);
    let unmarked: String = linked
        .lines()
        .map(without_line_mark)
        .collect::<Vec<_>>()
        .join("\n");
    let unstyled: String = unmarked
        .chars()
        .filter(|c| !matches!(c, '*' | '`' | '~'))
        .collect();
    without_emphasis_underscores(&unstyled)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
}

/// Compare the final body with the final keys, not just the links added by an edit.
/// A repeated reference needs just one target. The target itself only comes from the list.
///
/// # Errors
/// [`LinkError::Mismatch`] names every key missing on either side.
pub fn check_link_text<'a>(
    headline: Option<&str>,
    text: &str,
    keys: impl IntoIterator<Item = &'a str>,
) -> Result<(), LinkError> {
    let held: BTreeSet<_> = keys.into_iter().collect();
    let named = named_keys(headline, text);
    let named = named.iter().map(String::as_str).collect::<BTreeSet<_>>();
    if held == named {
        return Ok(());
    }
    let mut why = String::new();
    for (side, missing) in [
        ("links", named.difference(&held)),
        ("text", held.difference(&named)),
    ] {
        let keys = missing.copied().collect::<Vec<_>>();
        if !keys.is_empty() {
            why.push_str(&format!("Missing from {side}: {}. ", keys.join(", ")));
        }
    }
    Err(LinkError::Mismatch(why))
}

fn named_keys(headline: Option<&str>, text: &str) -> BTreeSet<String> {
    let mut named = BTreeSet::new();
    // A question renders its headline and detail separately. Code and reference
    // definitions in one cannot affect the other.
    for part in headline.into_iter().chain([text]) {
        if !part.contains("./ref/") {
            continue;
        }
        let (prose, definitions) = prose_and_definitions(part);
        read_links(&prose, Some(&definitions), |_, address| {
            if let Some(key) = address.strip_prefix("./ref/")
                && key_refusal(key).is_none()
            {
                named.insert(key.to_owned());
            }
        });
    }
    named
}

/// This rule deliberately applies to the person's board edits from every client.
/// A text-only save is not a replacement link list. Leave old disagreements
/// alone in both directions; only the last mention of a held key removes it.
pub(crate) fn deleted_references(
    old: &str,
    new: &str,
    links: &[Link],
) -> Result<Vec<String>, LinkError> {
    let before = named_keys(None, old);
    let after = named_keys(None, new);
    let held: BTreeSet<_> = links.iter().map(|link| link.key.as_str()).collect();
    if let Some(key) = after
        .difference(&before)
        .find(|key| !held.contains(key.as_str()))
    {
        return Err(LinkError::UnlinkedReference(key.clone()));
    }
    Ok(links
        .iter()
        .filter(|link| before.contains(&link.key) && !after.contains(&link.key))
        .map(|link| link.key.clone())
        .collect())
}

/// Skip a bullet or ordered marker, including the gap before its content.
fn list_content(line: &str) -> Option<&str> {
    let tail = line.strip_prefix(['-', '*', '+']).or_else(|| {
        let suffix = line.trim_start_matches(|ch: char| ch.is_ascii_digit());
        if !(1..=9).contains(&(line.len() - suffix.len())) {
            return None;
        }
        suffix.strip_prefix(['.', ')'])
    })?;
    tail.strip_prefix([' ', '\t']).map(str::trim_start)
}

/// Strip code blocks and collect definitions before visiting their uses, which may precede them.
fn prose_and_definitions(text: &str) -> (String, BTreeMap<String, &str>) {
    let mut prose = String::with_capacity(text.len());
    let mut definitions = BTreeMap::new();
    let mut fence = None;
    let mut list_columns = Vec::new();
    let mut paragraph = false;
    for mut line in text.lines() {
        prose.push('\n');
        while let Some(rest) = line.trim_start().strip_prefix('>') {
            line = rest.strip_prefix(' ').unwrap_or(rest);
        }
        let mut trimmed = line.trim_start();
        let indent = line[..line.len() - trimmed.len()]
            .bytes()
            .fold(0, |col, b| {
                if b == b'\t' {
                    col + 4 - col % 4
                } else {
                    col + 1
                }
            });
        if let Some((ch, width, base)) = fence {
            let tail = trimmed.trim_start_matches(ch);
            if indent < base + 4 && trimmed.len() - tail.len() >= width && tail.trim().is_empty() {
                fence = None;
            }
            continue;
        }
        if trimmed.is_empty() {
            paragraph = false;
            continue;
        }
        // Indented code cannot interrupt prose. In a list its four columns
        // start at the item's content, not at the left margin.
        while list_columns.last().is_some_and(|&col| col > indent) {
            list_columns.pop();
        }
        if !paragraph && indent >= list_columns.last().copied().unwrap_or(0) + 4 {
            continue;
        }
        if let Some(content) = list_content(trimmed) {
            prose.push('\n');
            list_columns.push(indent + trimmed.len() - content.len());
            trimmed = content;
        }
        paragraph = false;
        if let Some(ch @ ('`' | '~')) = trimmed.chars().next() {
            let tail = trimmed.trim_start_matches(ch);
            let width = trimmed.len() - tail.len();
            if width >= 3 && (ch != '`' || !tail.contains('`')) {
                fence = Some((ch, width, list_columns.last().copied().unwrap_or(0)));
                continue;
            }
        }
        if let Some((label, rest)) = trimmed.strip_prefix('[').and_then(|s| s.split_once("]:"))
            && !label.contains(']')
            && let Some(address) = rest.split_whitespace().next()
        {
            definitions
                .entry(normal_label(label))
                .or_insert(unbracket(address));
            continue;
        }
        // Headings and table rows are separate inline contexts, even with
        // no intervening blank line. List markers above start a fresh one too.
        let hashes = trimmed.len() - trimmed.trim_start_matches('#').len();
        let separate = ((1..=6).contains(&hashes) && trimmed[hashes..].starts_with(' '))
            || trimmed.starts_with('|');
        if separate {
            prose.push('\n');
        }
        prose.push_str(line);
        if separate {
            prose.push('\n');
        }
        paragraph = !separate;
    }
    (prose, definitions)
}

fn normal_label(label: &str) -> String {
    label
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn unbracket(address: &str) -> &str {
    address
        .strip_prefix('<')
        .and_then(|s| s.strip_suffix('>'))
        .unwrap_or(address)
}

fn anchor_href(tag: &str) -> Option<&str> {
    let mut rest = tag.strip_prefix(['a', 'A'])?;
    while rest.starts_with(char::is_whitespace) {
        let name = rest.trim_start().split(['=', ' ', '\t', '\n']).next()?;
        rest = &rest.trim_start()[name.len()..];
        let Some(value) = rest.trim_start().strip_prefix('=') else {
            continue;
        };
        let value = value.trim_start();
        let (attr, tail) = if let Some(quote @ ('\'' | '"')) = value.chars().next() {
            value[1..].split_once(quote)?
        } else {
            value.split_at(value.find(char::is_whitespace).unwrap_or(value.len()))
        };
        if name.eq_ignore_ascii_case("href") {
            return Some(attr);
        }
        rest = tail;
    }
    None
}

/// A quoted title may itself contain a closing parenthesis.
fn link_end(text: &str, rendered: bool) -> Option<(&str, &str)> {
    let (inside, rest) = text.split_once(')')?;
    if rendered && let Some(space) = inside.trim_start().find(char::is_whitespace) {
        let title = text.trim_start()[space..].trim_start();
        if let Some(quote @ ('\'' | '"')) = title.chars().next() {
            let (_, tail) = title[1..].split_once(quote)?;
            let tail = tail.trim_start().strip_prefix(')')?;
            return Some((&text[..text.len() - tail.len() - 1], tail));
        }
    }
    Some((inside, rest))
}

/// The same label/address reader serves plain notices and rendered references. Notices
/// retain their single-line, literal treatment of examples and image labels.
fn read_links<'a>(
    text: &'a str,
    definitions: Option<&BTreeMap<String, &'a str>>,
    mut visit: impl FnMut(std::ops::Range<usize>, &'a str),
) {
    let mut opens = Vec::new();
    let mut at = 0;
    let rendered = definitions.is_some();
    while at < text.len() {
        let rest = &text[at..];
        let Some(ch) = rest.chars().next() else { break };
        let start = at;
        at += ch.len_utf8();
        match ch {
            '\\' if rendered
                && text
                    .as_bytes()
                    .get(at)
                    .is_some_and(u8::is_ascii_punctuation) =>
            {
                at += 1
            }
            '`' if rendered => {
                let width = rest.len() - rest.trim_start_matches('`').len();
                at = start + width;
                let block = text[at..].split("\n\n").next().unwrap_or_default();
                let mut tail = block;
                while let Some(pos) = tail.find('`') {
                    let run = &tail[pos..];
                    tail = run.trim_start_matches('`');
                    if run.len() - tail.len() == width {
                        at += block.len() - tail.len();
                        break;
                    }
                }
            }
            '<' if rendered => {
                if let Some((tag, _)) = rest[1..].split_once('>')
                    && let Some(href) = anchor_href(tag)
                {
                    visit(start..at, href);
                    at += tag.len() + 1;
                }
            }
            '\n' if !rendered || rest.starts_with("\n\n") => opens.clear(),
            '[' if rendered || opens.is_empty() => opens.push(start),
            ']' => {
                let Some(open) = opens.pop() else { continue };
                let label = &text[open + 1..start];
                let after = &text[at..];
                let address = if let Some((inside, _)) =
                    after.strip_prefix('(').and_then(|t| link_end(t, rendered))
                {
                    if !rendered && inside.contains('\n') {
                        continue;
                    }
                    at += inside.len() + 2;
                    if rendered {
                        let inside = inside.trim();
                        let (dest, title) = inside
                            .split_at(inside.find(char::is_whitespace).unwrap_or(inside.len()));
                        let title = title.trim();
                        if !title.is_empty()
                            && !(title.len() >= 2
                                && title.starts_with(['\'', '"'])
                                && title.as_bytes().first() == title.as_bytes().last())
                        {
                            continue;
                        }
                        unbracket(dest)
                    } else {
                        inside
                    }
                } else if let Some(defs) = definitions {
                    if defs.is_empty() {
                        continue;
                    }
                    let id = after
                        .strip_prefix('[')
                        .and_then(|s| s.split_once(']'))
                        .map(|(id, _)| id);
                    let Some(dest) =
                        defs.get(&normal_label(id.filter(|s| !s.is_empty()).unwrap_or(label)))
                    else {
                        continue;
                    };
                    if let Some(id) = id {
                        at += id.len() + 2;
                    }
                    *dest
                } else {
                    continue;
                };
                if !rendered || !text[..open].ends_with('!') {
                    visit(open + 1..start, address);
                    opens.clear();
                }
            }
            _ => {}
        }
    }
}

fn links_as_labels(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut from = 0;
    read_links(text, None, |label, address| {
        let before = &text[from..label.start - 1];
        out.push_str(before.strip_suffix('!').unwrap_or(before));
        from = label.end + address.len() + 3;
        out.push_str(&text[label]);
    });
    out.push_str(&text[from..]);
    out
}

/// A line without the heading or quote mark that starts it.
fn without_line_mark(line: &str) -> &str {
    let body = line.trim_start_matches([' ', '\t']);
    let hashes = body.len() - body.trim_start_matches('#').len();
    let rest = if hashes > 0 {
        &body[hashes.min(6)..]
    } else if body.starts_with('>') {
        body.trim_start_matches('>')
    } else {
        return line;
    };
    rest.trim_start_matches([' ', '\t'])
}

/// Underscores that mark emphasis dropped; one inside a word, as `file_name`
/// holds, kept.
fn without_emphasis_underscores(text: &str) -> String {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::with_capacity(text.len());
    let mut i = 0;
    while i < chars.len() {
        if chars[i] != '_' {
            out.push(chars[i]);
            i += 1;
            continue;
        }
        let start = i;
        while i < chars.len() && chars[i] == '_' {
            i += 1;
        }
        let inside = start > 0
            && chars[start - 1].is_alphanumeric()
            && chars.get(i).is_some_and(|c| c.is_alphanumeric());
        if inside {
            out.extend(&chars[start..i]);
        }
    }
    out
}

/// Whether a node of `kind` carries links: a card and every thread entry.
#[must_use]
pub fn carries_links(kind: WorkNodeKind) -> bool {
    kind.is_item() || kind.is_entry()
}

/// The board identities on a card whose whole thread is `thread`: everyone
/// who wrote on it, by the id they wrote under, and everyone any item names,
/// by the id `names` gives that name. A name with no id anywhere is not here:
/// a link to a person is always by id.
#[must_use]
pub fn people_on(thread: &[WorkNode], names: &BoardNames) -> BTreeSet<Uuid> {
    ids_on(thread, names).map(|(_, id, _)| id).collect()
}

/// The id to link each person on a card whose whole thread is `thread` by,
/// keyed by the name they go by now, so an old name and its current one are
/// one person: the id `names` gives them now, else the last id any of their
/// names wrote under. Every id here is one [`people_on`] holds, so a link
/// made from it is accepted; a person with no id anywhere is absent, as they
/// are there.
#[must_use]
pub fn person_ids_on(thread: &[WorkNode], names: &BoardNames) -> BTreeMap<String, Uuid> {
    let mut wrote = BTreeMap::new();
    let mut bound = BTreeMap::new();
    for (name, id, source) in ids_on(thread, names) {
        let current = names.current(name).to_owned();
        match source {
            IdSource::Wrote => wrote.insert(current, id),
            IdSource::Bound => bound.insert(current, id),
        };
    }
    wrote.extend(bound);
    wrote
}

/// Where a name's id on a card came from.
enum IdSource {
    /// The id stored on an item the name wrote.
    Wrote,
    /// The id the board gives the name now.
    Bound,
}

/// Each name on `thread` with an id it holds, in thread order: one rule for
/// what a person link is checked against and what the picker offers.
fn ids_on<'a>(
    thread: &'a [WorkNode],
    names: &'a BoardNames,
) -> impl Iterator<Item = (&'a str, Uuid, IdSource)> + 'a {
    thread.iter().flat_map(move |node| {
        let wrote = node
            .author
            .id()
            .and_then(|id| Uuid::parse_str(id).ok())
            .map(|id| (node.author.as_str(), id, IdSource::Wrote));
        let bound = std::iter::once(node.author.as_str())
            .chain(node.to.iter().map(String::as_str))
            .filter_map(move |name| {
                names
                    .id_of(name)
                    .and_then(|id| Uuid::parse_str(id).ok())
                    .map(|id| (name, id, IdSource::Bound))
            });
        wrote.into_iter().chain(bound)
    })
}

/// What a linked file's bytes are pinned to.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub enum LinkPin {
    /// A file committed in a repository, read from that commit.
    Git {
        /// The repository's root, absolute.
        repo_root: String,
        /// The file's path inside the repository, `/`-separated.
        repo_path: String,
        /// The commit, 40 hex digits.
        commit: String,
        /// The id of the file's blob at that commit.
        blob: String,
        /// The branch the link was made on; "changed since" compares with
        /// this branch's head, never another's.
        branch: String,
    },
    /// A file no commit holds, pinned by its bytes.
    Content {
        /// Its size in bytes.
        size: u64,
        /// Lowercase hex SHA-256 of its bytes.
        sha256: String,
        /// Where the file was before it was copied into the project, when it
        /// came from outside it; absent for a file pointed at where it lies.
        #[serde(default, skip_serializing_if = "Option::is_none")]
        copied_from: Option<String>,
    },
}

/// A range of lines, 1-based and inclusive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct LineRange {
    /// The first line.
    pub start: u32,
    /// The last line.
    pub end: u32,
}

impl LineRange {
    /// The range, or why it names no lines.
    ///
    /// # Errors
    /// [`LinkError::BadLines`] when `start` is 0 or after `end`.
    pub fn new(start: u32, end: u32) -> Result<Self, LinkError> {
        if start == 0 || start > end {
            return Err(LinkError::BadLines { start, end });
        }
        Ok(Self { start, end })
    }

    /// Whether the range lies within `bytes`.
    ///
    /// # Errors
    /// [`LinkError::LinesOutOfRange`] when it runs past the last line.
    pub fn check(&self, bytes: &[u8]) -> Result<(), LinkError> {
        let lines = line_count(bytes);
        if self.start == 0 || self.start > self.end || u64::from(self.end) > lines {
            return Err(LinkError::LinesOutOfRange {
                start: self.start,
                end: self.end,
                lines,
            });
        }
        Ok(())
    }
}

/// How many lines `bytes` hold: a final line with no newline counts, and a
/// newline at the very end does not start another. `\r\n` counts once, so a
/// file's line numbers are the same whatever its line endings.
#[must_use]
pub fn line_count(bytes: &[u8]) -> u64 {
    let newlines = bytes.iter().filter(|b| **b == b'\n').count() as u64;
    match bytes.last() {
        None | Some(b'\n') => newlines,
        Some(_) => newlines + 1,
    }
}

/// Why a file cannot be linked or read by its pin.
#[derive(Debug, thiserror::Error)]
pub enum LinkError {
    /// The body and list disagree about which keys the item uses.
    #[error(
        "{0}Add the missing links or references, or remove the unmatched ones. Write each reference in the plain form `[label](./ref/key)`."
    )]
    Mismatch(String),
    /// A new reference in a text-only edit names no link on the card.
    #[error("There is no link for “{0}”. Remove that reference and save again.")]
    UnlinkedReference(String),
    /// The commit holds only a Git LFS pointer, so the lines are not there.
    #[error("{path} is stored with Git LFS: Hylla can't pin its lines")]
    LfsPointer {
        /// The file.
        path: String,
    },
    /// The file could not be read at the commit it would be pinned to.
    #[error("{path} cannot be read at its commit: {source}")]
    Revision {
        /// The file.
        path: String,
        /// Why.
        #[source]
        source: PinnedGitError,
    },
    /// A range that names no lines.
    #[error("lines {start} to {end} name no lines: the first line is 1 and the range runs forward")]
    BadLines {
        /// The first line given.
        start: u32,
        /// The last line given.
        end: u32,
    },
    /// A range past the file's last line.
    #[error("lines {start} to {end} are not all in the file, which has {lines} lines")]
    LinesOutOfRange {
        /// The first line given.
        start: u32,
        /// The last line given.
        end: u32,
        /// How many lines the file has.
        lines: u64,
    },
    /// The attachment carries no pin, so there is nothing to read it by.
    #[error("{path} was attached, not linked, so it has no pinned version")]
    NotPinned {
        /// The file.
        path: String,
    },
    /// A stored pin that does not agree with itself or with the repository.
    #[error("the pin stored for {path} is not well formed: {reason}")]
    PinMismatch {
        /// The file.
        path: String,
        /// What disagrees.
        reason: String,
    },
    /// A key the text cannot name.
    #[error("the link key {key:?} cannot be used: {reason}")]
    BadKey {
        /// The key as given.
        key: String,
        /// Why not.
        reason: String,
    },
    /// A key used twice in one item, so its text would name two things.
    #[error("the link key {key:?} is used more than once in this item")]
    DuplicateKey {
        /// The key.
        key: String,
    },
    /// A link added under a key the item already holds: an add never replaces a link in
    /// passing, so the one there stays as made.
    #[error(
        "the item already holds a link keyed `{key}`; remove that link by its key first, or add this one under another key"
    )]
    KeyTaken {
        /// The key.
        key: String,
    },
    /// A link removed by a key the item does not hold, so the removal names nothing.
    #[error("the item holds no link keyed `{key}`, so it cannot be removed")]
    KeyUnknown {
        /// The key.
        key: String,
    },
    /// A person target for someone not on the card before this item: being
    /// named by the item being written does not count.
    #[error("{id} is not on this card yet, so this item cannot tag them")]
    NotOnCard {
        /// Their board identity.
        id: Uuid,
    },
    /// A person target whose id is not a board identity's.
    #[error("{id:?} is not a board identity: {reason}")]
    NotAnIdentity {
        /// The id as given.
        id: String,
        /// Why not.
        reason: String,
    },
    /// A new card that both links `id` and names it among its related work nodes. The two would
    /// share one edge, and an edit dropping the link could not tell whether the edge was the
    /// link's to close.
    #[error("{id} is both linked and named as related; give it once")]
    AlsoRelated {
        /// The target named twice.
        id: NodeId,
    },
    /// A card or comment target that names another kind of node.
    #[error("{id} is a {found:?}, not a {expected}")]
    WrongTarget {
        /// The id given.
        id: NodeId,
        /// What the target said it was.
        expected: &'static str,
        /// What it is.
        found: WorkNodeKind,
    },
    /// A file target's lines run past the pinned file's last line.
    #[error("lines {start} to {end} are not all in {path}, which has {lines} lines")]
    LinesPastPin {
        /// The file.
        path: String,
        /// The first line given.
        start: u32,
        /// The last line given.
        end: u32,
        /// How many lines the pinned bytes hold.
        lines: u64,
    },
    /// `HEAD` is on no branch and the request named none, so "changed
    /// since" would have no branch to compare with. Never guessed.
    #[error(
        "{path} is in a repository whose HEAD is on no branch, and the link names no branch to compare with"
    )]
    NoBranch {
        /// The file.
        path: String,
    },
    /// The commit an attachment is pinned to cannot be read; its bytes are
    /// never replaced with today's file.
    #[error("{path} cannot be shown as linked at commit {commit}: {detail}")]
    RevisionUnavailable {
        /// The file.
        path: String,
        /// The pinned commit.
        commit: String,
        /// Why.
        reason: RevisionReason,
        /// The full reason.
        detail: String,
    },
}

/// Why a pinned commit cannot be shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum RevisionReason {
    /// The commit is not in the repository.
    NotInRepo,
    /// The repository's folder is gone.
    RepoMissing,
    /// The folder holds no readable repository.
    NotAGitRepo,
    /// A shallow clone that may stop before the commit.
    Shallow,
    /// The commit holds a Git LFS pointer, not the file.
    LfsPointer,
    /// The repository could not be read for another reason, given in the
    /// outcome's detail.
    Unreadable,
}

/// Why "changed since" cannot be told.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum UnknownReason {
    /// The branch the link was made on no longer exists.
    BranchGone,
    /// The repository could not be read.
    RepoUnreadable,
}

/// Whether the file differs today from the pinned bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "state", rename_all = "snake_case")]
pub enum Changed {
    /// The head of the pin's branch holds the same blob.
    Unchanged,
    /// The head of the pin's branch holds a different blob there.
    Edited,
    /// The head of the pin's branch holds no file there; a rename reads so.
    Gone,
    /// Nothing can be compared, for the reason given. Never a guess.
    Unknown {
        /// Why.
        reason: UnknownReason,
    },
    /// The file is pinned by its bytes, not a commit.
    NotTracked,
}

/// What reading a linked file by its pin gives.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PinnedRead {
    /// The pinned bytes.
    Pinned {
        /// The bytes, exactly as pinned.
        bytes: Vec<u8>,
        /// Whether today's file differs.
        changed: Changed,
    },
    /// The pinned commit cannot be read. No bytes, and never today's file.
    RevisionUnavailable {
        /// The pinned commit.
        commit: String,
        /// Why.
        reason: RevisionReason,
        /// The full reason, for "More".
        detail: String,
    },
    /// A file pinned by its bytes has changed; other lines are never shown
    /// in their place.
    ContentChanged {
        /// The file.
        path: String,
    },
    /// A file pinned by its bytes is gone.
    ContentGone {
        /// The file.
        path: String,
        /// Why it cannot be read.
        reason: String,
    },
    /// The owner has not trusted the file. Nothing was read: not the
    /// repository, not the file.
    TrustRequired {
        /// What the stored decisions say.
        trust: FileTrust,
    },
}

/// Where a linked file was found, which says how it is pinned.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum FilePlace {
    /// Committed in the project's repository: pinned to `HEAD`'s commit.
    Committed,
    /// In the project, but in no commit: pointed at where it lies, pinned
    /// by its bytes.
    Untracked,
    /// Outside the project: copied in, then pinned by the copy's bytes.
    CopiedIn,
}

/// A file resolved for a link: its pinned record, not yet written.
#[derive(Debug, Clone)]
pub struct PinnedFile {
    /// The attachment record, with its pin.
    pub file: AttachmentFile,
    /// Where it was found.
    pub place: FilePlace,
    /// How many lines the pinned bytes hold.
    pub lines: u64,
    /// The file had edits, staged or not, that the pinned commit does not
    /// hold, so they are not in the link. Always `false` for a file pinned
    /// by its bytes, whose pin is the bytes on disk.
    pub uncommitted_edits: bool,
    /// `HEAD` was on no branch, so the branch recorded is the one the
    /// request named, not one the person checked out.
    pub branch_is_fallback: bool,
    /// This pin saved a new copy into the project, which its write must
    /// take back if the write fails. `false` when no copy was made, or when
    /// a copy of the same bytes already made was reused.
    pub made_copy: bool,
}

pub(crate) fn revision_reason(e: &PinnedGitError) -> Option<RevisionReason> {
    Some(match e {
        PinnedGitError::RepoMissing { .. } => RevisionReason::RepoMissing,
        PinnedGitError::NotAGitRepo { .. } => RevisionReason::NotAGitRepo,
        PinnedGitError::Shallow { .. } => RevisionReason::Shallow,
        PinnedGitError::NotInRepo { .. } => RevisionReason::NotInRepo,
        PinnedGitError::LfsPointer { .. } => RevisionReason::LfsPointer,
        PinnedGitError::Unreadable { .. } => RevisionReason::Unreadable,
        PinnedGitError::NotInCommit { .. }
        | PinnedGitError::NotAFile { .. }
        | PinnedGitError::TooLarge { .. }
        | PinnedGitError::BranchGone { .. }
        | PinnedGitError::Malformed { .. } => return None,
    })
}

/// `path` relative to `root`, `/`-separated, when it lies below it.
fn repo_relative(path: &Path, root: &Path) -> Option<String> {
    let rest = path.strip_prefix(root).ok()?;
    let parts: Option<Vec<&str>> = rest
        .components()
        .map(|c| match c {
            Component::Normal(name) => name.to_str(),
            _ => None,
        })
        .collect();
    let parts = parts?;
    (!parts.is_empty()).then(|| parts.join("/"))
}

fn refused(path: &Path, reason: impl Into<String>) -> NewFileError {
    NewFileError::Work(WorkError::AttachmentPath {
        path: path.display().to_string(),
        reason: reason.into(),
    })
}

fn stopped(path: &Path, e: &tokio::task::JoinError) -> NewFileError {
    refused(path, format!("the read stopped: {e}"))
}

/// The pinned record for a link to `path` from the project `project_dir` is
/// in, with `lines` checked against the pinned bytes. Nothing is stored:
/// the caller writes the record with the item that links it.
///
/// - Committed in the project's repository: pinned to `HEAD`'s commit and
///   read from it, whatever the work tree holds now. The branch recorded is
///   the one `HEAD` is on, or `detached_branch` when `HEAD` is on none; with
///   none named there, the link is refused ([`LinkError::NoBranch`]).
/// - In the project but in no commit, ignored files included: pointed at
///   where it lies and pinned by its bytes. Nothing is copied.
/// - Outside the project: copied into the project's attachments folder as
///   attaching does, then pinned by the copy's bytes. The lines are checked
///   before the copy is made, so a refused link leaves no file behind.
///
/// # Errors
/// [`LinkError`] for a Git LFS file, an unreadable commit or lines outside
/// the file; every refusal attaching or copying the file would make.
pub async fn pin_file(
    work: &WorkGraph,
    settings: &SettingsDb,
    project_dir: &str,
    path: &str,
    lines: Option<LineRange>,
    detached_branch: Option<&str>,
) -> Result<PinnedFile, NewFileError> {
    pin_file_reusing(
        work,
        settings,
        project_dir,
        path,
        lines,
        detached_branch,
        &[],
    )
    .await
}

/// [`pin_file`], reusing a copy already made of the same bytes: a file from
/// outside the project whose bytes one of `copies` holds is pinned to that
/// copy, and nothing new is saved, so one file linked twice, in one item or
/// across a card, is never a duplicate. A copy reused must
/// still hold those bytes on disk; one that does not is passed over.
///
/// # Errors
/// As [`pin_file`].
pub async fn pin_file_reusing(
    work: &WorkGraph,
    settings: &SettingsDb,
    project_dir: &str,
    path: &str,
    lines: Option<LineRange>,
    detached_branch: Option<&str>,
    copies: &[AttachmentFile],
) -> Result<PinnedFile, NewFileError> {
    let found = locate(work, settings, project_dir, path).await?;
    if found.outside {
        return copy_in(
            work,
            settings,
            project_dir,
            path,
            lines,
            found.policy,
            copies,
        )
        .await;
    }
    found.pin_inside(lines, detached_branch).await
}

/// Where a file a link names lies, against the project `project_dir` is in.
struct Located {
    real: PathBuf,
    repo: Option<PathBuf>,
    outside: bool,
    policy: AttachPolicy,
}

impl Located {
    /// [`pin_inside`] off the async runtime.
    async fn pin_inside(
        self,
        lines: Option<LineRange>,
        detached_branch: Option<&str>,
    ) -> Result<PinnedFile, NewFileError> {
        let detached = detached_branch.map(str::to_owned);
        let Self {
            real, repo, policy, ..
        } = self;
        let from = real.clone();
        tokio::task::spawn_blocking(move || {
            pin_inside(&from, repo.as_deref(), lines, detached.as_deref(), &policy)
        })
        .await
        .map_err(|e| stopped(&real, &e))?
    }
}

async fn locate(
    work: &WorkGraph,
    settings: &SettingsDb,
    project_dir: &str,
    path: &str,
) -> Result<Located, NewFileError> {
    let given = PathBuf::from(path);
    if !given.is_absolute() {
        return Err(refused(&given, "the path must be absolute"));
    }
    let (root, repo) = new_file::project_root(Path::new(project_dir))?;
    let real = std::fs::canonicalize(&given).map_err(|e| {
        refused(
            &given,
            match e.kind() {
                std::io::ErrorKind::NotFound => "no file exists there".to_owned(),
                _ => e.to_string(),
            },
        )
    })?;
    let policy = work.attach_policy(AttachPolicy::new(new_file::max_bytes(settings).await?));
    Ok(Located {
        outside: !real.starts_with(&root),
        real,
        repo,
        policy,
    })
}

/// What linking `path` would pin, as [`pin_file`] judges it, with nothing
/// written: a file outside the project is read and its lines counted, but
/// not copied, and its record names the file where it lies. The line
/// chooser reads this before the person picks lines, so it can say first
/// that a file will be copied in, that its uncommitted edits are left out,
/// or which branch a detached `HEAD` records.
///
/// # Errors
/// As [`pin_file`], the copy's own write aside.
pub async fn probe_link(
    work: &WorkGraph,
    settings: &SettingsDb,
    project_dir: &str,
    path: &str,
    detached_branch: Option<&str>,
) -> Result<PinnedFile, NewFileError> {
    let found = locate(work, settings, project_dir, path).await?;
    if !found.outside {
        return found.pin_inside(None, detached_branch).await;
    }
    let (name, bytes) = new_file::read_for_copy(work, settings, path).await?;
    // Every check the copy's save makes before a byte is written.
    new_file::admit(work, settings, project_dir, &name, bytes.len() as u64).await?;
    let from = path.to_owned();
    let Located { real, policy, .. } = found;
    let at = real.clone();
    tokio::task::spawn_blocking(move || {
        let file = AttachmentFile::probe(&at, None, &policy)?;
        finish(
            file.pin_content(Some(from)),
            &bytes,
            None,
            FilePlace::CopiedIn,
        )
    })
    .await
    .map_err(|e| stopped(&real, &e))?
}

/// [`pin_file`] for a file inside the project.
fn pin_inside(
    real: &Path,
    repo: Option<&Path>,
    lines: Option<LineRange>,
    detached_branch: Option<&str>,
    policy: &AttachPolicy,
) -> Result<PinnedFile, NewFileError> {
    if let Some(repo_root) = repo
        && let Some(repo_path) = repo_relative(real, repo_root)
        && let Some(pinned) = pin_committed(real, repo_root, &repo_path, detached_branch, policy)?
    {
        let mut done = finish(pinned.file, &pinned.bytes, lines, FilePlace::Committed)?;
        done.uncommitted_edits = pinned.uncommitted_edits;
        done.branch_is_fallback = pinned.branch_is_fallback;
        return Ok(done);
    }
    let file = AttachmentFile::probe(real, None, policy)?;
    let bytes = file.read_verified(policy)?;
    finish(file.pin_content(None), &bytes, lines, FilePlace::Untracked)
}

/// A file pinned to `HEAD`'s commit, before its lines are checked.
struct Committed {
    file: AttachmentFile,
    bytes: Vec<u8>,
    uncommitted_edits: bool,
    branch_is_fallback: bool,
}

/// The Git-pinned record for `repo_path`, when `HEAD`'s commit holds it.
fn pin_committed(
    real: &Path,
    repo_root: &Path,
    repo_path: &str,
    detached_branch: Option<&str>,
    policy: &AttachPolicy,
) -> Result<Option<Committed>, NewFileError> {
    let link = |source: PinnedGitError| {
        NewFileError::Work(WorkError::Link(LinkError::Revision {
            path: real.display().to_string(),
            source,
        }))
    };
    let root = Utf8PathBuf::from_path_buf(repo_root.to_path_buf())
        .map_err(|_| refused(repo_root, "the path is not valid UTF-8"))?;
    let head = hylla_ingest::head_state(&root).map_err(link)?;
    let Some(commit) = head.commit else {
        return Ok(None);
    };
    let (branch, branch_is_fallback) = match (head.checked_out, detached_branch) {
        (CheckedOut::Branch(name), _) => (name, false),
        (CheckedOut::Detached { .. } | CheckedOut::OtherRef(_), Some(named)) => {
            (named.to_owned(), true)
        }
        (CheckedOut::Detached { .. } | CheckedOut::OtherRef(_), None) => {
            // Only a committed file needs a branch; an untracked one is
            // pinned by its bytes whatever HEAD is on.
            return match hylla_ingest::blob_at(&root, &commit, repo_path, policy.max_bytes()) {
                Err(PinnedGitError::NotInCommit { .. }) => Ok(None),
                _ => Err(NewFileError::Work(WorkError::Link(LinkError::NoBranch {
                    path: real.display().to_string(),
                }))),
            };
        }
    };
    let (file, bytes) =
        match AttachmentFile::probe_git(repo_root, &commit, repo_path, &branch, policy) {
            Ok(found) => found,
            Err(WorkError::Link(LinkError::Revision {
                source: PinnedGitError::NotInCommit { .. },
                ..
            })) => return Ok(None),
            Err(other) => return Err(other.into()),
        };
    let uncommitted_edits =
        hylla_ingest::uncommitted_edits(&root, &commit, repo_path).map_err(link)?;
    Ok(Some(Committed {
        file,
        bytes,
        uncommitted_edits,
        branch_is_fallback,
    }))
}

fn finish(
    file: AttachmentFile,
    bytes: &[u8],
    lines: Option<LineRange>,
    place: FilePlace,
) -> Result<PinnedFile, NewFileError> {
    if let Some(range) = lines {
        range.check(bytes).map_err(WorkError::Link)?;
    }
    Ok(PinnedFile {
        file,
        place,
        lines: line_count(bytes),
        uncommitted_edits: false,
        branch_is_fallback: false,
        made_copy: false,
    })
}

/// The first of `copies` that is a copy brought in from outside the project
/// with exactly `size` bytes hashing to `sha256`.
fn copy_of_bytes<'a>(
    copies: &'a [AttachmentFile],
    size: u64,
    sha256: &str,
) -> impl Iterator<Item = &'a AttachmentFile> {
    copies.iter().filter(move |f| {
        matches!(
            f.pinned(),
            Some(LinkPin::Content { size: s, sha256: h, copied_from: Some(_) })
                if *s == size && h == sha256
        )
    })
}

/// [`pin_file`] for a file outside the project: copied in, as attaching
/// copies one, after its lines are checked; or pinned to one of `copies`
/// that already holds its bytes.
async fn copy_in(
    work: &WorkGraph,
    settings: &SettingsDb,
    project_dir: &str,
    path: &str,
    lines: Option<LineRange>,
    policy: AttachPolicy,
    copies: &[AttachmentFile],
) -> Result<PinnedFile, NewFileError> {
    let (name, bytes) = new_file::read_for_copy(work, settings, path).await?;
    if let Some(range) = lines {
        range.check(&bytes).map_err(WorkError::Link)?;
    }
    let size = bytes.len() as u64;
    let sha256 = crate::attachment::sha256_hex(&bytes);
    let candidates: Vec<AttachmentFile> = copy_of_bytes(copies, size, &sha256).cloned().collect();
    if !candidates.is_empty() {
        let check = policy.clone();
        let kept = tokio::task::spawn_blocking(move || {
            candidates
                .into_iter()
                .find(|copy| copy.read_verified(&check).is_ok())
        })
        .await
        .map_err(|e| stopped(Path::new(path), &e))?;
        if let Some(copy) = kept {
            return finish(copy, &bytes, None, FilePlace::CopiedIn);
        }
    }
    let admitted = new_file::admit(work, settings, project_dir, &name, size).await?;
    let from = path.to_owned();
    tokio::task::spawn_blocking(move || {
        let saved = new_file::save(&admitted, &bytes)?;
        // The copy as it now lies on disk is what the pin names, so its own
        // bytes are what the lines are counted on.
        let copy = saved.read_verified(&policy)?;
        let mut pinned = finish(
            saved.pin_content(Some(from)),
            &copy,
            None,
            FilePlace::CopiedIn,
        )?;
        pinned.made_copy = true;
        Ok(pinned)
    })
    .await
    .map_err(|e| stopped(Path::new(path), &e))?
}

/// Whether each of `files` differs today from what it pins, in order:
/// `None` for a file no link pinned, [`Changed::NotTracked`] for one pinned
/// by its bytes, which nothing reads. A `Git` pin compares the head of its
/// own branch, never the work tree; every pin into one repository is
/// compared through ONE open of it, and no blob is read. The caller has
/// checked trust for each file it passes.
///
/// Blocking.
#[must_use]
pub fn changes_since(files: &[AttachmentFile]) -> Vec<Option<Changed>> {
    let mut out: Vec<Option<Changed>> = files
        .iter()
        .map(|f| match f.pinned() {
            None => None,
            Some(LinkPin::Content { .. }) => Some(Changed::NotTracked),
            Some(LinkPin::Git { .. }) => Some(Changed::Unknown {
                reason: UnknownReason::RepoUnreadable,
            }),
        })
        .collect();
    let mut repos: std::collections::BTreeMap<&str, Vec<usize>> = std::collections::BTreeMap::new();
    for (i, f) in files.iter().enumerate() {
        if let Some(LinkPin::Git { repo_root, .. }) = f.pinned() {
            repos.entry(repo_root.as_str()).or_default().push(i);
        }
    }
    for (root, at) in repos {
        let pins: Vec<(&str, &str, &str)> = at
            .iter()
            .filter_map(|&i| match files[i].pinned() {
                Some(LinkPin::Git {
                    repo_path,
                    blob,
                    branch,
                    ..
                }) => Some((branch.as_str(), repo_path.as_str(), blob.as_str())),
                _ => None,
            })
            .collect();
        let wanted: Vec<(&str, &str)> = pins.iter().map(|(b, p, _)| (*b, *p)).collect();
        let Ok(found) = hylla_ingest::blob_oids_at_branch_heads(Utf8Path::new(root), &wanted)
        else {
            // Every pin there stays "can't tell": the repository did not open.
            continue;
        };
        for ((&i, (_, _, blob)), today) in at.iter().zip(&pins).zip(found) {
            out[i] = Some(match today {
                Ok(Some(today)) if today == *blob => Changed::Unchanged,
                Ok(Some(_)) => Changed::Edited,
                Ok(None) => Changed::Gone,
                Err(PinnedGitError::BranchGone { .. }) => Changed::Unknown {
                    reason: UnknownReason::BranchGone,
                },
                Err(_) => Changed::Unknown {
                    reason: UnknownReason::RepoUnreadable,
                },
            });
        }
    }
    out
}

impl WorkGraph {
    /// The attachment `id` read by its pin, after the trust check: see
    /// [`AttachmentFile::read_pinned`].
    ///
    /// # Errors
    /// As [`attachment`](Self::attachment) and
    /// [`AttachmentFile::read_pinned`].
    pub async fn read_pinned_attachment(
        &self,
        id: &hylla_model::NodeId,
        policy: &AttachPolicy,
        trust: FileTrust,
    ) -> Result<(crate::WorkNode, PinnedRead), WorkError> {
        let node = self.attachment(id).await?;
        let file = node
            .attachment
            .clone()
            .ok_or_else(|| WorkError::UnknownAttachment {
                id: id.as_str().to_owned(),
            })?;
        let policy = self.attach_policy(policy.clone());
        let read = tokio::task::spawn_blocking(move || file.read_pinned(&policy, trust))
            .await
            .map_err(|e| WorkError::AttachmentGone {
                path: node.body.clone(),
                reason: format!("read task failed: {e}"),
            })??;
        Ok((node, read))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A refusal or a push says an item's words as a reader sees them
    /// rendered: a link by its label, never its address.
    #[test]
    fn plain_words_keep_a_links_label_and_drop_its_address() {
        assert_eq!(
            plain_words("Same rule as [the other card](./ref/c1)?"),
            "Same rule as the other card?"
        );
        assert_eq!(
            plain_words("Look: ![the chart](./c.png) and [docs](https://x.org/a_b)."),
            "Look: the chart and docs."
        );
        assert_eq!(
            plain_words("**One** `two` ~~three~~ _four_"),
            "One two three four"
        );
        assert_eq!(plain_words("# Heading\n> quoted"), "Heading quoted");
        assert_eq!(
            plain_words("Set file_name in max_bytes"),
            "Set file_name in max_bytes"
        );
        assert_eq!(plain_words("  first\n\n  second  "), "first second");
        assert_eq!(plain_words("Pick [a] or (b)"), "Pick [a] or (b)");
        assert_eq!(plain_words("ends [open"), "ends [open");
        assert_eq!(plain_words("[x](no close"), "[x](no close");
    }

    /// The app says an item's words for names and notices
    /// (`app/src/modules/markdown/plainWords.ts`); both read these pairs, so
    /// a refusal and the board can never say one item two ways.
    #[test]
    fn plain_words_match_the_apps_pairs() {
        let path = hylla_config::source_root::test_workspace_root()
            .expect("runtime workspace")
            .join("app/src/modules/markdown/plain-words-vectors.json");
        let vectors: serde_json::Value =
            serde_json::from_str(&std::fs::read_to_string(path).expect("read the shared pairs"))
                .expect("the shared pairs are JSON");
        let pairs = vectors["pairs"].as_array().expect("a list of pairs");
        assert!(!pairs.is_empty(), "the shared file holds no pairs");
        for pair in pairs {
            let markdown = pair["markdown"].as_str().expect("markdown text");
            let plain = pair["plain"].as_str().expect("plain text");
            assert_eq!(plain_words(markdown), plain, "{markdown:?}");
        }
    }

    #[test]
    fn link_keys_match_the_page() {
        let path = hylla_config::source_root::test_workspace_root()
            .unwrap()
            .join("app/src/modules/markdown/ref-vectors.json");
        #[derive(Deserialize)]
        struct Case {
            markdown: String,
            keys: Vec<String>,
            #[serde(rename = "knownDifference")]
            difference: Option<String>,
            #[serde(default, rename = "rustKeys")]
            rust_keys: Vec<String>,
            #[serde(default)]
            inline: bool,
        }
        let cases: Vec<Case> = serde_json::from_slice(&std::fs::read(path).unwrap()).unwrap();
        assert!(!cases.is_empty());
        for Case {
            markdown,
            keys,
            difference,
            rust_keys,
            inline,
        } in cases
        {
            let expected = if let Some(reason) = difference {
                assert_ne!(keys, rust_keys, "retire the exception: {reason}");
                rust_keys
            } else {
                keys
            };
            let headline = inline.then_some(markdown.as_str());
            let body = if inline { "" } else { &markdown };
            check_link_text(headline, body, expected.iter().map(String::as_str))
                .unwrap_or_else(|e| panic!("{markdown:?}: {e}"));
        }
    }

    /// An id says which kind of node it names, for every kind, because ids
    /// are built from the kind; an id built some other way says nothing.
    #[tokio::test]
    async fn an_id_says_its_nodes_kind() {
        let storage = hylla_storage_sqlite::SqliteStorage::open_in_memory_as(
            hylla_storage_sqlite::StoreRole::Work,
        )
        .await
        .expect("open");
        let work = WorkGraph::from_storage(std::sync::Arc::new(storage))
            .await
            .expect("schema");
        for kind in WorkNodeKind::ALL {
            let id = work.id_for(kind, "k1").expect("id");
            assert_eq!(WorkNodeKind::of_id(&id), Some(kind), "{id}");
        }
        for odd in [
            "hylla.work@main/question",
            "hylla.work@main/nothing/k1",
            "other@main/question/k1",
            "hylla.work@main/question/k1/more",
        ] {
            let id: NodeId = serde_json::from_value(serde_json::Value::from(odd)).expect("an id");
            assert_eq!(WorkNodeKind::of_id(&id), None, "{odd}");
        }
    }

    /// `HEAD`'s commit and branch come from one open, so a `HEAD` moving in
    /// between cannot pair a commit with another commit's branch. The other
    /// two opens read the blob by its commit id and the status against that
    /// commit's tree, which no move of `HEAD` changes.
    #[test]
    fn a_committed_file_reads_head_once() {
        use hylla_ingest::testing::{git_opens_on_this_thread, git_repo::GitRepo};
        let dir = tempfile::tempdir().expect("dir");
        let root = std::fs::canonicalize(dir.path()).expect("canonical");
        let repo = GitRepo::init(&root);
        repo.commit("main", None, &[("a.txt", b"a\n")]);
        repo.checkout("main", &[("a.txt", b"a\n")]);
        let policy = AttachPolicy::new(std::num::NonZeroU64::new(1 << 20).expect("non-zero"));
        let before = git_opens_on_this_thread();
        let pinned = pin_inside(
            &root.join("a.txt"),
            Some(&root),
            None,
            Some("main"),
            &policy,
        )
        .expect("pinned");
        assert_eq!(pinned.place, FilePlace::Committed);
        assert_eq!(
            git_opens_on_this_thread() - before,
            3,
            "HEAD once (commit and branch together), the blob once, the status once"
        );
    }

    /// Every link into one repository is compared through one open of it,
    /// and each answers as its own branch says; a file pinned by its bytes
    /// and an unpinned one open nothing.
    #[test]
    fn a_cards_changes_open_each_repository_once() {
        use hylla_ingest::testing::{git_opens_on_this_thread, git_repo::GitRepo};
        let dir = tempfile::tempdir().expect("dir");
        let root = std::fs::canonicalize(dir.path()).expect("canonical");
        let repo = GitRepo::init(&root);
        let files: [(&str, &[u8]); 2] = [("a.txt", b"a\n"), ("b.txt", b"b\n")];
        let first = repo.commit("main", None, &files);
        repo.checkout("main", &files);
        let policy = AttachPolicy::new(std::num::NonZeroU64::new(1 << 20).expect("non-zero"));
        let pin = |name: &str| {
            AttachmentFile::probe_git(&root, &first, name, "main", &policy)
                .expect("pinned")
                .0
        };
        let (a, b) = (pin("a.txt"), pin("b.txt"));
        repo.commit(
            "main",
            Some(&first),
            &[("a.txt", b"a2\n"), ("b.txt", b"b\n")],
        );
        let plain = AttachmentFile::probe(&root.join("a.txt"), None, &policy).expect("probe");
        let by_bytes = plain.clone().pin_content(None);
        let before = git_opens_on_this_thread();
        let got = changes_since(&[a, plain, b, by_bytes]);
        assert_eq!(
            git_opens_on_this_thread() - before,
            1,
            "one open for both pins"
        );
        assert_eq!(
            got,
            [
                Some(Changed::Edited),
                None,
                Some(Changed::Unchanged),
                Some(Changed::NotTracked)
            ]
        );
    }

    #[test]
    fn lines_are_counted_the_same_whatever_the_line_endings() {
        assert_eq!(line_count(b""), 0);
        assert_eq!(line_count(b"a"), 1);
        assert_eq!(line_count(b"a\n"), 1);
        assert_eq!(line_count(b"a\nb"), 2);
        assert_eq!(line_count(b"a\r\nb\r\n"), 2);
        assert_eq!(line_count(b"\n\n"), 2);
    }

    #[test]
    fn a_range_must_start_at_one_or_later_and_run_forward() {
        assert!(matches!(
            LineRange::new(0, 3),
            Err(LinkError::BadLines { .. })
        ));
        assert!(matches!(
            LineRange::new(4, 3),
            Err(LinkError::BadLines { .. })
        ));
        let range = LineRange::new(2, 3).expect("range");
        assert!(range.check(b"1\n2\n3\n").is_ok());
        assert!(matches!(
            range.check(b"1\n2\n"),
            Err(LinkError::LinesOutOfRange { lines: 2, .. })
        ));
    }
}
