//! How a board item reaches a session over its channel: the whole text, or a
//! first line with a way to read the rest of that one item (DL-482).
//!
//! Declared data, one `settings` row per session plus a default
//! ([`BOARD_CHANNEL_SHAPE_KEY`]), so two sessions never rewrite one row. A
//! shape may hold for a stated time and then give way to the one under it
//! (DL-483 item 1). The time is judged at each read and nothing is written
//! when it ends, so a session that restarts, or never reads, cannot leave a
//! timed shape in force past its end.

use std::collections::BTreeSet;
use std::num::NonZeroU32;

use serde::{Deserialize, Serialize};
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

use crate::change_set::{DecidedRequest, SettingsChangeSet, ShownChange, SqlRow, SqlValue};
use crate::seed::{SeedRow, seed_set};
use crate::util;
use crate::{SettingsDb, SettingsError};

/// The `settings` key holding the default [`BoardChannelShape`].
pub const BOARD_CHANNEL_SHAPE_KEY: &str = "board.channel_shape";
/// Every session's own row is this, then its board name.
pub const BOARD_CHANNEL_SHAPE_KEY_PREFIX: &str = "board.channel_shape.";

const SEED_BOARD_CHANNEL_SHAPE: &str = include_str!("../seed/board_channel_shape.json");

/// The `settings` key of `name`'s own row.
fn name_key(name: &str) -> String {
    format!("{BOARD_CHANNEL_SHAPE_KEY_PREFIX}{name}")
}

fn refused(reason: impl Into<String>) -> SettingsError {
    SettingsError::InvalidBoardChannelShape {
        reason: reason.into(),
    }
}

/// A stored row that does not parse, naming the way back: until it is reset, the
/// first item due ends the board channel again at every reconnect.
fn corrupt_row(key: &str, cause: impl std::fmt::Display) -> SettingsError {
    SettingsError::CorruptRow(format!(
        "settings `{key}`: {cause}; reset it with `hylla settings reset {key}`"
    ))
}

/// A stored row as its type, refused naming `key`. Serde's derived readers also
/// take a JSON array, by position, and that gets past `deny_unknown_fields`: `[{…}]`
/// would read as a base nobody wrote. So the row and its parts must be objects.
fn parse_row(key: &str, value: serde_json::Value) -> Result<BoardChannelShape, SettingsError> {
    let holds_objects = value.as_object().is_some_and(|row| {
        ["base", "timed"].iter().all(|part| {
            row.get(*part)
                .is_none_or(|held| held.is_object() || held.is_null())
        })
    });
    if !holds_objects {
        return Err(corrupt_row(
            key,
            "a row, its base and its timed shape must each be a JSON object",
        ));
    }
    serde_json::from_value(value).map_err(|e| corrupt_row(key, e))
}

/// Which shape is asked for, before its length is checked.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ChannelShapeKind {
    /// The item's whole text.
    Full,
    /// Its first line and a way to read the rest.
    Preview,
}

/// How one item goes out.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "ShapeWire", into = "ShapeWire")]
pub enum ChannelShape {
    /// The item's whole text.
    Full,
    /// Its first line, cut at `preview_chars`, and a way to read the rest.
    Preview {
        /// The most characters of the first line that go out. Always declared
        /// by whoever asks for a preview: no length ships.
        preview_chars: NonZeroU32,
    },
}

impl ChannelShape {
    /// The shape `kind` names with `preview_chars`.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardChannelShape`] for a preview with no length
    /// or a length of 0, and for a length given to the whole text.
    pub fn declare(
        kind: ChannelShapeKind,
        preview_chars: Option<u32>,
    ) -> Result<Self, SettingsError> {
        match (kind, preview_chars) {
            (ChannelShapeKind::Full, None) => Ok(Self::Full),
            (ChannelShapeKind::Full, Some(_)) => {
                Err(refused("preview_chars is given, but full cuts nothing"))
            }
            (ChannelShapeKind::Preview, None) => Err(refused(
                "preview needs preview_chars: no length ships, so the caller declares it",
            )),
            (ChannelShapeKind::Preview, Some(chars)) => NonZeroU32::new(chars)
                .map(|preview_chars| Self::Preview { preview_chars })
                .ok_or_else(|| refused("preview_chars is 0, so nothing of the item would go out")),
        }
    }

    /// Which kind this is, and its length when it has one.
    #[must_use]
    pub fn parts(self) -> (ChannelShapeKind, Option<u32>) {
        match self {
            Self::Full => (ChannelShapeKind::Full, None),
            Self::Preview { preview_chars } => {
                (ChannelShapeKind::Preview, Some(preview_chars.get()))
            }
        }
    }
}

/// A shape as a row holds it, so one flat object is what a person reads in a
/// request and a length on the whole text is refused rather than ignored.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct ShapeWire {
    mode: ChannelShapeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preview_chars: Option<u32>,
}

impl TryFrom<ShapeWire> for ChannelShape {
    type Error = SettingsError;

    fn try_from(wire: ShapeWire) -> Result<Self, SettingsError> {
        Self::declare(wire.mode, wire.preview_chars)
    }
}

impl From<ChannelShape> for ShapeWire {
    fn from(shape: ChannelShape) -> Self {
        let (mode, preview_chars) = shape.parts();
        Self {
            mode,
            preview_chars,
        }
    }
}

/// A shape that holds until a stated time.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize)]
#[serde(try_from = "TimedWire")]
pub struct TimedShape {
    /// The shape while it holds.
    pub shape: ChannelShape,
    /// The first moment it no longer holds, in UTC.
    pub until: OffsetDateTime,
}

impl TimedShape {
    /// `shape` for `seconds` from `now`.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardChannelShape`] for no time at all, or a
    /// time past what a stored date can say.
    pub fn for_seconds(
        shape: ChannelShape,
        seconds: u64,
        now: OffsetDateTime,
    ) -> Result<Self, SettingsError> {
        if seconds == 0 {
            return Err(refused(
                "for_seconds is 0, so the shape would end as it began; leave it out to change \
                 the shape for good",
            ));
        }
        let too_long = || refused(format!("for_seconds {seconds} ends past any stored date"));
        let span = i64::try_from(seconds).map_err(|_| too_long())?;
        let until = now
            .checked_to_offset(UtcOffset::UTC)
            .and_then(|now| now.checked_add(time::Duration::seconds(span)))
            .ok_or_else(too_long)?;
        if until.format(&Rfc3339).is_err() {
            return Err(too_long());
        }
        Ok(Self { shape, until })
    }
}

/// A timed shape as a row holds it: the shape's own fields and when it ends.
#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TimedWire {
    mode: ChannelShapeKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    preview_chars: Option<u32>,
    until: String,
}

impl TryFrom<TimedWire> for TimedShape {
    type Error = SettingsError;

    fn try_from(wire: TimedWire) -> Result<Self, SettingsError> {
        let until = OffsetDateTime::parse(&wire.until, &Rfc3339).map_err(|e| {
            refused(format!(
                "until {:?} is not an RFC 3339 time: {e}",
                wire.until
            ))
        })?;
        // A row is hand-editable, so its end can name a moment UTC cannot hold.
        let until = until.checked_to_offset(UtcOffset::UTC).ok_or_else(|| {
            refused(format!(
                "until {:?} is past any time UTC can say",
                wire.until
            ))
        })?;
        // Every show of the row formats this end, so one no stored date can say
        // would stop `settings list` and `get` with no key named.
        if until.format(&Rfc3339).is_err() {
            return Err(refused(format!(
                "until {:?} falls outside the years a stored date can say",
                wire.until
            )));
        }
        Ok(Self {
            shape: ChannelShape::declare(wire.mode, wire.preview_chars)?,
            until,
        })
    }
}

impl Serialize for TimedShape {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let (mode, preview_chars) = self.shape.parts();
        let until = self
            .until
            .format(&Rfc3339)
            .map_err(serde::ser::Error::custom)?;
        TimedWire {
            mode,
            preview_chars,
            until,
        }
        .serialize(serializer)
    }
}

/// One `board.channel_shape` row. The default row always holds a base; a
/// session's own row need not, and then follows the default.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardChannelShape {
    /// The shape while no timed one holds.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub base: Option<ChannelShape>,
    /// A shape that holds until its end, over the base.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timed: Option<TimedShape>,
}

impl BoardChannelShape {
    fn live_timed(&self, now: OffsetDateTime) -> Option<&TimedShape> {
        self.timed.as_ref().filter(|timed| now < timed.until)
    }
}

/// What a write changes on a session's own row.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelShapeWrite {
    /// The shape from now on: any timed one ends with this write.
    Permanent(ChannelShape),
    /// A shape until its end, replacing any timed one. The base stays.
    Timed(TimedShape),
}

/// Which part of which row decided a shape.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChannelShapeSource {
    /// The session's own row, while its timed shape holds.
    NameTimed,
    /// The session's own row, its base.
    NameBase,
    /// The default row, while its timed shape holds.
    DefaultTimed,
    /// The default row, its base.
    DefaultBase,
}

impl ChannelShapeSource {
    /// The source's name on the wire.
    #[must_use]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::NameTimed => "name_timed",
            Self::NameBase => "name_base",
            Self::DefaultTimed => "default_timed",
            Self::DefaultBase => "default_base",
        }
    }
}

/// The shape a session's items go out in at one moment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelShapeNow {
    /// The key of the session's own row, when it has one.
    pub row: Option<String>,
    /// The shape.
    pub shape: ChannelShape,
    /// What decided it.
    pub source: ChannelShapeSource,
    /// When it ends, for a timed shape.
    pub until: Option<OffsetDateTime>,
}

/// What the person and the session that asked read when a yes comes after the
/// time the ask named. Shape time starts at the ask, so a late yes would write an
/// end already past, and that write would end any shape still running.
pub const TIMED_ASK_ENDED: &str =
    "This asked for a time that has ended, so nothing changed. The asker can ask again.";

/// What a shape reads as inside a sentence, when the default cannot be read.
const DEFAULT_WORDS: &str = "what the default holds";

fn is_shape_key(key: &str) -> bool {
    key == BOARD_CHANNEL_SHAPE_KEY || key.starts_with(BOARD_CHANNEL_SHAPE_KEY_PREFIX)
}

/// Whether `setting`, as a change names it, is a `board.channel_shape` row.
fn is_shape_setting(setting: &str) -> bool {
    setting
        .strip_prefix("settings · ")
        .is_some_and(is_shape_key)
}

/// How many changes `shown` is to a person: a shape row is one setting, however
/// many of its fields move.
#[must_use]
pub fn changes_counted(shown: &[ShownChange]) -> usize {
    let mut rows = BTreeSet::new();
    let mut others = 0;
    for line in shown {
        if is_shape_setting(&line.setting) {
            rows.insert(line.setting.as_str());
        } else {
            others += 1;
        }
    }
    others + rows.len()
}

/// Whether `decided`, on a request showing `shown`, is a yes refused because the
/// time it asked for had ended. Such a decision says so, and never "denied": the
/// person pressed Approve.
#[must_use]
pub fn timed_ask_refused(decided: &DecidedRequest, shown: &[ShownChange]) -> bool {
    !decided.approved
        && decided.comment.as_deref() == Some(TIMED_ASK_ENDED)
        && shown.iter().any(|line| is_shape_setting(&line.setting))
}

/// A shape inside a sentence: "whole items", or "first line only, up to 200
/// characters".
fn shape_words(shape: ChannelShape) -> String {
    match shape {
        ChannelShape::Full => "whole items".to_owned(),
        ChannelShape::Preview { preview_chars } if preview_chars.get() == 1 => {
            "first line only, up to 1 character".to_owned()
        }
        ChannelShape::Preview { preview_chars } => {
            format!("first line only, up to {preview_chars} characters")
        }
    }
}

/// A length of time in the largest unit that holds it whole, so nothing is
/// rounded: 86400 seconds reads as 1 day, 90 seconds never as 2 minutes.
fn length_words(seconds: u64) -> String {
    const UNITS: [(u64, &str); 3] = [(86_400, "day"), (3_600, "hour"), (60, "minute")];
    let (count, unit) = UNITS
        .iter()
        .find(|(size, _)| seconds.is_multiple_of(*size) && seconds > 0)
        .map_or((seconds, "second"), |(size, unit)| (seconds / size, *unit));
    if count == 1 {
        format!("1 {unit}")
    } else {
        format!("{count} {unit}s")
    }
}

/// One `board.channel_shape` row a request changes.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelShapeAsk {
    key: String,
    before: Option<BoardChannelShape>,
    after: Option<BoardChannelShape>,
}

impl ChannelShapeAsk {
    /// The setting as a change names it.
    #[must_use]
    pub fn setting(&self) -> String {
        format!("settings · {}", self.key)
    }

    /// The timed shape this request writes. One the row already held is not
    /// asked for, so its end says nothing about this request.
    fn asked_timed(&self) -> Option<TimedShape> {
        let before = self.before.and_then(|row| row.timed);
        self.after
            .and_then(|row| row.timed)
            .filter(|timed| before != Some(*timed))
    }

    /// Whether the time this request asked for is over at `now`.
    fn ended_at(&self, now: OffsetDateTime) -> bool {
        self.asked_timed().is_some_and(|timed| now >= timed.until)
    }

    /// The shape asked for, read from the row alone; for the record of a
    /// request already decided, when what held then is no longer known.
    #[must_use]
    pub fn asked_words(&self) -> String {
        self.after
            .and_then(|row| row.timed.map(|timed| timed.shape).or(row.base))
            .map_or_else(|| DEFAULT_WORDS.to_owned(), shape_words)
    }
}

/// How long a timed ask holds, in parts, so each screen can say the end in the
/// reader's own time.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimedAskWords {
    /// The session that asked.
    pub session: String,
    /// The length in plain words: "10 minutes".
    pub length: String,
    /// The end, RFC 3339 in UTC.
    pub until: String,
    /// The shape that returns at the end, in words.
    pub returns_to: String,
}

impl TimedAskWords {
    /// The whole line for a surface with no clock of the reader's, so it says UTC.
    #[must_use]
    pub fn line_in_utc(&self) -> String {
        format!(
            "For {} from when {} asked, until {}. Then it goes back to {}.",
            self.length,
            self.session,
            crate::labels::value_words(crate::labels::ValueWords::Moment, &self.until),
            self.returns_to
        )
    }
}

/// One shape row of a request, as the person deciding reads it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ChannelShapeAskWords {
    /// The setting as a change names it.
    pub setting: String,
    /// The setting's name.
    pub name: String,
    /// What holds now, in words.
    pub now: String,
    /// What the request would make it, in words.
    pub would_be: String,
    /// How long, for a timed ask.
    pub timed: Option<TimedAskWords>,
}

impl ChannelShapeAskWords {
    /// "Now: whole items. Would be: first line only, up to 200 characters."
    #[must_use]
    pub fn sentence(&self) -> String {
        format!("Now: {}. Would be: {}.", self.now, self.would_be)
    }
}

/// The row a change holds, as its type.
fn stored_row(key: &str, row: &SqlRow) -> Result<BoardChannelShape, SettingsError> {
    let Some(SqlValue::Text(text)) = row.get("value") else {
        return Err(corrupt_row(key, "it holds no JSON value"));
    };
    let value = serde_json::from_str(text).map_err(|e| corrupt_row(key, e))?;
    parse_row(key, value)
}

/// Every `board.channel_shape` row `changes` writes; no other setting is read.
///
/// # Errors
/// [`SettingsError::CorruptRow`] for a row the request would write that does not
/// parse. A row it replaces may be damaged: replacing it is the repair.
pub fn channel_shape_asks(
    changes: &SettingsChangeSet,
) -> Result<Vec<ChannelShapeAsk>, SettingsError> {
    let mut asks = Vec::new();
    for change in &changes.rows {
        if change.table != "settings" {
            continue;
        }
        let Some(SqlValue::Text(key)) = change.key.get("key") else {
            continue;
        };
        if !is_shape_key(key) {
            continue;
        }
        asks.push(ChannelShapeAsk {
            key: key.clone(),
            before: change
                .before
                .as_ref()
                .and_then(|row| stored_row(key, row).ok()),
            after: change
                .after
                .as_ref()
                .map(|row| stored_row(key, row))
                .transpose()?,
        });
    }
    Ok(asks)
}

/// Whether `changes` asks for a timed shape whose time is over at `now`.
pub(crate) fn asks_an_ended_time(
    changes: &SettingsChangeSet,
    now: OffsetDateTime,
) -> Result<bool, SettingsError> {
    Ok(channel_shape_asks(changes)?
        .iter()
        .any(|ask| ask.ended_at(now)))
}

/// The shipped default, parsed and checked; a malformed seed is a build defect
/// surfaced as a typed error.
///
/// # Errors
/// [`SettingsError::Json`] when the seed does not parse;
/// [`SettingsError::InvalidBoardChannelShape`] when it holds no base.
pub fn shipped_board_channel_shape() -> Result<BoardChannelShape, SettingsError> {
    let shipped: BoardChannelShape = serde_json::from_str(SEED_BOARD_CHANNEL_SHAPE)?;
    if shipped.base.is_none() {
        return Err(refused("the shipped default holds no base"));
    }
    Ok(shipped)
}

impl SettingsDb {
    /// Writes the shipped default unless it was seeded before, so a user's edit
    /// or removal survives every later open. Returns the count inserted.
    ///
    /// # Errors
    /// A malformed shipped seed, timestamp, or driver failures.
    pub async fn seed_default_board_channel_shape(&self) -> Result<usize, SettingsError> {
        let value = serde_json::to_string(&shipped_board_channel_shape()?)?;
        let now = util::now_rfc3339()?;
        seed_set(
            self.conn(),
            "settings",
            "INSERT INTO settings (key, value, updated_at) VALUES (?1, ?2, ?3)
             ON CONFLICT(key) DO NOTHING",
            vec![SeedRow {
                key: BOARD_CHANNEL_SHAPE_KEY.to_owned(),
                params: vec![
                    crate::db::Value::Text(BOARD_CHANNEL_SHAPE_KEY.to_owned()),
                    crate::db::Value::Text(value),
                    crate::db::Value::Text(now.clone()),
                ],
            }],
            &now,
        )
        .await
    }

    /// The row at `key`, default or a session's own; `None` when absent.
    ///
    /// # Errors
    /// [`SettingsError::CorruptRow`] naming `key` for a row that does not parse;
    /// driver failures otherwise.
    pub async fn board_channel_shape_row(
        &self,
        key: &str,
    ) -> Result<Option<BoardChannelShape>, SettingsError> {
        let Some(entry) = self.setting_get(key).await? else {
            return Ok(None);
        };
        parse_row(key, entry.value).map(Some)
    }

    /// Every session's own row, by key.
    ///
    /// # Errors
    /// As [`Self::board_channel_shape_row`].
    pub async fn board_channel_shape_name_rows(
        &self,
    ) -> Result<Vec<(String, BoardChannelShape)>, SettingsError> {
        let rows = self
            .setting_list_prefix(BOARD_CHANNEL_SHAPE_KEY_PREFIX)
            .await?;
        rows.items
            .into_iter()
            .map(|entry| {
                let row = parse_row(&entry.key, entry.value)?;
                Ok((entry.key, row))
            })
            .collect()
    }

    /// The row belonging to a session going by `names`, the current name
    /// first: an older name's row counts only while the current name has none.
    async fn board_channel_shape_own_row(
        &self,
        names: &[String],
    ) -> Result<Option<(String, BoardChannelShape)>, SettingsError> {
        for name in names {
            let key = name_key(name);
            if let Some(row) = self.board_channel_shape_row(&key).await? {
                return Ok(Some((key, row)));
            }
        }
        Ok(None)
    }

    /// The shape a session going by `names` gets at `now`: its own live timed
    /// shape, else its base, else the default's live timed shape, else the
    /// default's base. Writes nothing, so an ended shape needs no one to end it.
    ///
    /// # Errors
    /// [`SettingsError::Undeclared`] when the default row is absent, whatever
    /// the session's own row holds, so a removed default never waits for a
    /// timed shape to end before it is found. [`SettingsError::CorruptRow`] for
    /// a row that does not parse, or a default with no base; driver failures
    /// otherwise.
    pub async fn board_channel_shape_of(
        &self,
        names: &[String],
        now: OffsetDateTime,
    ) -> Result<ChannelShapeNow, SettingsError> {
        let default = self
            .board_channel_shape_row(BOARD_CHANNEL_SHAPE_KEY)
            .await?
            .ok_or(SettingsError::Undeclared {
                key: BOARD_CHANNEL_SHAPE_KEY,
                what: "the board channel cannot tell whether to send items whole or cut",
            })?;
        let Some(default_base) = default.base else {
            return Err(SettingsError::CorruptRow(format!(
                "settings `{BOARD_CHANNEL_SHAPE_KEY}`: it holds no base, so a session with no \
                 shape of its own has none; restore it with `hylla settings reset \
                 {BOARD_CHANNEL_SHAPE_KEY}`"
            )));
        };
        let own = self.board_channel_shape_own_row(names).await?;
        let row = own.as_ref().map(|(key, _)| key.clone());
        let shape_now = |shape, source, until| ChannelShapeNow {
            row: row.clone(),
            shape,
            source,
            until,
        };
        if let Some((_, own)) = &own {
            if let Some(timed) = own.live_timed(now) {
                return Ok(shape_now(
                    timed.shape,
                    ChannelShapeSource::NameTimed,
                    Some(timed.until),
                ));
            }
            if let Some(base) = own.base {
                return Ok(shape_now(base, ChannelShapeSource::NameBase, None));
            }
        }
        if let Some(timed) = default.live_timed(now) {
            return Ok(shape_now(
                timed.shape,
                ChannelShapeSource::DefaultTimed,
                Some(timed.until),
            ));
        }
        Ok(shape_now(
            default_base,
            ChannelShapeSource::DefaultBase,
            None,
        ))
    }

    /// Writes `write` to the current name's row, `names` first being the
    /// current name. A session whose only row was under an older name keeps
    /// that row's base, since a timed write leaves the base alone.
    ///
    /// # Errors
    /// [`SettingsError::InvalidBoardChannelShape`] for no name at all;
    /// serialization, timestamp or driver failures, or a stored row that does
    /// not parse.
    pub async fn board_channel_shape_set(
        &self,
        names: &[String],
        write: ChannelShapeWrite,
    ) -> Result<(), SettingsError> {
        let Some(current) = names.first() else {
            return Err(refused("no session name to write under"));
        };
        let row = match write {
            ChannelShapeWrite::Permanent(shape) => BoardChannelShape {
                base: Some(shape),
                timed: None,
            },
            ChannelShapeWrite::Timed(timed) => BoardChannelShape {
                base: self
                    .board_channel_shape_own_row(names)
                    .await?
                    .and_then(|(_, row)| row.base),
                timed: Some(timed),
            },
        };
        self.setting_set(&name_key(current), &serde_json::to_value(row)?)
            .await
    }

    /// Removes the row of every name in `names`, so the session follows the
    /// default again. Returns how many rows went.
    ///
    /// # Errors
    /// Driver failures.
    pub async fn board_channel_shape_clear(
        &self,
        names: &[String],
    ) -> Result<usize, SettingsError> {
        let mut removed = 0;
        for name in names {
            if self.setting_delete(&name_key(name)).await? {
                removed += 1;
            }
        }
        Ok(removed)
    }

    /// [`Self::channel_shape_ask_words`] at this moment.
    ///
    /// # Errors
    /// As [`Self::channel_shape_ask_words`].
    pub async fn channel_shape_ask_words_now(
        &self,
        ask: &ChannelShapeAsk,
        seconds: Option<u64>,
    ) -> Result<ChannelShapeAskWords, SettingsError> {
        self.channel_shape_ask_words(ask, seconds, OffsetDateTime::now_utc())
            .await
    }

    /// `ask` as the person deciding reads it at `now`; `seconds` is how long the
    /// ask named. A row that cannot be read says so in the words: this text is
    /// how the person reaches Deny, so it never stops the card.
    ///
    /// # Errors
    /// A malformed `board.aliases` row or a driver failure reading it; an end no
    /// stored date can say.
    pub async fn channel_shape_ask_words(
        &self,
        ask: &ChannelShapeAsk,
        seconds: Option<u64>,
        now: OffsetDateTime,
    ) -> Result<ChannelShapeAskWords, SettingsError> {
        let session = ask.key.strip_prefix(BOARD_CHANNEL_SHAPE_KEY_PREFIX);
        let names = match session {
            Some(name) => self.board_names().await?.all_names_of(name),
            None => Vec::new(),
        };
        let held = self.board_channel_shape_of(&names, now).await.map_or_else(
            |_| "cannot be read".to_owned(),
            |read| shape_words(read.shape),
        );
        let default = match self.board_channel_shape_row(BOARD_CHANNEL_SHAPE_KEY).await {
            Ok(Some(BoardChannelShape {
                base: Some(base), ..
            })) => shape_words(base),
            _ => DEFAULT_WORDS.to_owned(),
        };
        let base = ask.after.and_then(|row| row.base).map(shape_words);
        let would_be = ask
            .after
            .and_then(|row| row.timed.map(|timed| timed.shape).or(row.base))
            .map_or_else(|| default.clone(), shape_words);
        let timed = ask
            .asked_timed()
            .map(|timed| {
                Ok::<_, SettingsError>(TimedAskWords {
                    session: session.unwrap_or("the session").to_owned(),
                    length: seconds.map_or_else(|| "a set time".to_owned(), length_words),
                    until: timed.until.format(&Rfc3339).map_err(|_| {
                        refused("the end of the time asked for falls outside any stored date")
                    })?,
                    returns_to: base.unwrap_or_else(|| default.clone()),
                })
            })
            .transpose()?;
        Ok(ChannelShapeAskWords {
            setting: ask.setting(),
            name: crate::labels::settings_key_words(&ask.key),
            now: held,
            would_be,
            timed,
        })
    }

    /// Returns the default row to what Hylla ships, never to no row: with none
    /// declared, the first item due ends every board channel.
    ///
    /// # Errors
    /// A malformed shipped seed, serialization, timestamp or driver failures.
    pub async fn board_channel_shape_reset_default(&self) -> Result<(), SettingsError> {
        self.setting_set(
            BOARD_CHANNEL_SHAPE_KEY,
            &serde_json::to_value(shipped_board_channel_shape()?)?,
        )
        .await
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(stamp: &str) -> OffsetDateTime {
        OffsetDateTime::parse(stamp, &Rfc3339).expect("stamp")
    }

    fn preview(chars: u32) -> ChannelShape {
        ChannelShape::Preview {
            preview_chars: NonZeroU32::new(chars).expect("non-zero"),
        }
    }

    fn timed(shape: ChannelShape, until: &str) -> TimedShape {
        TimedShape {
            shape,
            until: at(until),
        }
    }

    fn names(list: &[&str]) -> Vec<String> {
        list.iter().map(|s| (*s).to_owned()).collect()
    }

    const NOW: &str = "2026-11-01T12:00:00Z";
    const LATER: &str = "2026-11-01T13:00:00Z";

    async fn seeded() -> SettingsDb {
        let db = SettingsDb::open_in_memory().await.expect("open");
        db.seed_default_board_channel_shape().await.expect("seed");
        db
    }

    /// Exactly what the row holds now, so a test can tell a read wrote nothing.
    async fn raw(db: &SettingsDb, key: &str) -> Option<(serde_json::Value, OffsetDateTime)> {
        db.setting_get(key)
            .await
            .expect("read")
            .map(|entry| (entry.value, entry.updated_at))
    }

    /// The shipped default is the whole text, and a person's own choice stays
    /// through every later open.
    #[tokio::test]
    async fn the_shipped_shape_is_full_and_a_users_row_survives_a_reseed() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        assert_eq!(
            db.seed_default_board_channel_shape().await.expect("seed"),
            1
        );
        assert_eq!(
            shipped_board_channel_shape().expect("shipped").base,
            Some(ChannelShape::Full)
        );
        assert_eq!(
            db.board_channel_shape_of(&names(&["orch"]), at(NOW))
                .await
                .expect("read")
                .shape,
            ChannelShape::Full
        );
        let edited = BoardChannelShape {
            base: Some(preview(40)),
            timed: None,
        };
        db.setting_set(
            BOARD_CHANNEL_SHAPE_KEY,
            &serde_json::to_value(edited).expect("row"),
        )
        .await
        .expect("edit");
        db.seed_default_board_channel_shape().await.expect("reseed");
        assert_eq!(
            db.board_channel_shape_row(BOARD_CHANNEL_SHAPE_KEY)
                .await
                .expect("read"),
            Some(edited)
        );
    }

    /// A row standing before the seed was ever recorded is someone's declaration,
    /// so the first seed leaves it as it is.
    #[tokio::test]
    async fn a_row_present_before_the_first_seed_keeps_what_it_holds() {
        let db = SettingsDb::open_in_memory().await.expect("open");
        let edited = BoardChannelShape {
            base: Some(preview(40)),
            timed: None,
        };
        db.setting_set(
            BOARD_CHANNEL_SHAPE_KEY,
            &serde_json::to_value(edited).expect("row"),
        )
        .await
        .expect("edit");
        assert_eq!(
            db.seed_default_board_channel_shape().await.expect("seed"),
            0,
            "the seed writes nothing over a row"
        );
        assert_eq!(
            db.board_channel_shape_row(BOARD_CHANNEL_SHAPE_KEY)
                .await
                .expect("read"),
            Some(edited)
        );
    }

    /// Which shape: the name row's live timed, else its base, else the default's
    /// live timed, else its base. The default's timed shape is live at each of the
    /// first three reads, so only the order can decide them.
    #[tokio::test]
    async fn the_walk_reads_the_name_row_before_the_defaults_live_timed() {
        const OWN_END: &str = "2026-11-01T12:30:00Z";
        let db = seeded().await;
        let who = names(&["orch"]);
        let own_key = name_key("orch");
        db.setting_set(
            BOARD_CHANNEL_SHAPE_KEY,
            &serde_json::to_value(BoardChannelShape {
                base: Some(ChannelShape::Full),
                timed: Some(timed(preview(7), LATER)),
            })
            .expect("row"),
        )
        .await
        .expect("default");
        db.board_channel_shape_set(&who, ChannelShapeWrite::Permanent(preview(200)))
            .await
            .expect("base");
        db.board_channel_shape_set(&who, ChannelShapeWrite::Timed(timed(preview(5), OWN_END)))
            .await
            .expect("timed");
        let read = |now| db.board_channel_shape_of(&who, now);

        assert_eq!(
            read(at(NOW)).await.expect("read"),
            ChannelShapeNow {
                row: Some(own_key.clone()),
                shape: preview(5),
                source: ChannelShapeSource::NameTimed,
                until: Some(at(OWN_END)),
            },
            "the name row's live timed comes first"
        );
        assert_eq!(
            read(at(OWN_END)).await.expect("read"),
            ChannelShapeNow {
                row: Some(own_key.clone()),
                shape: preview(200),
                source: ChannelShapeSource::NameBase,
                until: None,
            },
            "then the name row's base, over the default's live timed"
        );

        db.board_channel_shape_clear(&who).await.expect("clear");
        db.board_channel_shape_set(&who, ChannelShapeWrite::Timed(timed(preview(5), OWN_END)))
            .await
            .expect("a row with no base");
        assert_eq!(
            read(at(OWN_END)).await.expect("read"),
            ChannelShapeNow {
                row: Some(own_key.clone()),
                shape: preview(7),
                source: ChannelShapeSource::DefaultTimed,
                until: Some(at(LATER)),
            },
            "then the default's live timed"
        );
        assert_eq!(
            read(at(LATER)).await.expect("read"),
            ChannelShapeNow {
                row: Some(own_key.clone()),
                shape: ChannelShape::Full,
                source: ChannelShapeSource::DefaultBase,
                until: None,
            },
            "then the default's base"
        );
    }

    /// A row's end is stored in RFC 3339, which says only the years 0 to 9999, so
    /// a caller's moment outside them is refused before anything is stored. The
    /// first year it can say is the control.
    #[test]
    fn a_timed_end_no_stored_date_can_say_is_refused() {
        let start_of = |year| {
            time::Date::from_calendar_date(year, time::Month::January, 1)
                .expect("a date")
                .midnight()
                .assume_utc()
        };
        let e = TimedShape::for_seconds(ChannelShape::Full, 1, start_of(-1))
            .expect_err("year -1 has no stored form");
        assert!(e.is_declaration_refusal(), "{e:?}");
        let held = TimedShape::for_seconds(ChannelShape::Full, 1, start_of(0))
            .expect("year 0 has a stored form");
        assert_eq!(
            (held.until.year(), held.until.second()),
            (0, 1),
            "the end is one second on"
        );
    }

    /// A timed shape holds strictly before its end, and the end itself reverts
    /// it with no write at all.
    #[tokio::test]
    async fn a_timed_shape_holds_until_its_end_and_reverts_with_no_write() {
        let db = seeded().await;
        let who = names(&["orch"]);
        db.board_channel_shape_set(&who, ChannelShapeWrite::Timed(timed(preview(10), LATER)))
            .await
            .expect("timed");
        let key = name_key("orch");
        let stored = raw(&db, &key).await;
        let token = db.change_token().await.expect("token");

        let just_before = db
            .board_channel_shape_of(&who, at("2026-11-01T12:59:59Z"))
            .await
            .expect("read");
        assert_eq!(just_before.shape, preview(10));
        assert_eq!(just_before.source, ChannelShapeSource::NameTimed);
        assert_eq!(just_before.until, Some(at(LATER)));

        let at_the_end = db
            .board_channel_shape_of(&who, at(LATER))
            .await
            .expect("read");
        assert_eq!(at_the_end.shape, ChannelShape::Full, "the end is exclusive");
        assert_eq!(at_the_end.source, ChannelShapeSource::DefaultBase);
        assert_eq!(at_the_end.until, None);

        assert_eq!(raw(&db, &key).await, stored, "a read writes nothing");
        assert_eq!(db.change_token().await.expect("token"), token);
    }

    /// No length ships, so a preview with none is refused; each refusal is the
    /// caller's own to fix, and nothing lands.
    #[tokio::test]
    async fn preview_without_declared_chars_is_refused_and_writes_nothing() {
        let db = seeded().await;
        for (kind, chars) in [
            (ChannelShapeKind::Preview, None),
            (ChannelShapeKind::Preview, Some(0)),
            (ChannelShapeKind::Full, Some(10)),
        ] {
            let e = ChannelShape::declare(kind, chars).expect_err("refused");
            assert!(
                matches!(e, SettingsError::InvalidBoardChannelShape { .. }),
                "{e:?}"
            );
            assert!(e.is_declaration_refusal(), "{e:?}");
        }
        let now = at(NOW);
        for (seconds, what) in [(0, "no time"), (u64::MAX, "past any date")] {
            let e = TimedShape::for_seconds(ChannelShape::Full, seconds, now).expect_err(what);
            assert!(e.is_declaration_refusal(), "{what}: {e:?}");
        }
        assert_eq!(raw(&db, &name_key("orch")).await, None);
        // A stored row is held to the same rules: a length is never made up.
        for bad in [
            serde_json::json!({"base": {"mode": "preview"}}),
            serde_json::json!({"base": {"mode": "preview", "preview_chars": 0}}),
            serde_json::json!({"base": {"mode": "full", "preview_chars": 5}}),
        ] {
            db.setting_set(&name_key("orch"), &bad).await.expect("raw");
            let e = db
                .board_channel_shape_of(&names(&["orch"]), now)
                .await
                .expect_err("refused");
            assert!(matches!(e, SettingsError::CorruptRow(_)), "{bad}: {e:?}");
        }
    }

    /// The current name's row wins; an older name's counts only while the
    /// current name has none.
    #[tokio::test]
    async fn a_name_row_wins_and_the_current_name_beats_an_alias() {
        let db = seeded().await;
        let who = names(&["orch", "orchestrator", "hylla-main"]);
        let now = at(NOW);
        let set = |name: &'static str, shape| {
            let db = db.clone();
            async move {
                db.setting_set(
                    &name_key(name),
                    &serde_json::to_value(BoardChannelShape {
                        base: Some(shape),
                        timed: None,
                    })
                    .expect("row"),
                )
                .await
                .expect("row");
            }
        };
        set("hylla-main", preview(3)).await;
        let read = db.board_channel_shape_of(&who, now).await.expect("read");
        assert_eq!(read.shape, preview(3));
        assert_eq!(read.row.as_deref(), Some("board.channel_shape.hylla-main"));
        assert_eq!(read.source, ChannelShapeSource::NameBase);

        set("orchestrator", preview(2)).await;
        let read = db.board_channel_shape_of(&who, now).await.expect("read");
        assert_eq!(
            read.shape,
            preview(2),
            "aliases are read in their given order"
        );

        set("orch", ChannelShape::Full).await;
        let read = db.board_channel_shape_of(&who, now).await.expect("read");
        assert_eq!(read.shape, ChannelShape::Full);
        assert_eq!(read.row.as_deref(), Some("board.channel_shape.orch"));
    }

    /// A row that does not parse is named, never read as the whole text; an
    /// absent default names the way back.
    #[tokio::test]
    async fn a_corrupt_row_is_refused_naming_its_key() {
        let db = seeded().await;
        let now = at(NOW);
        let who = names(&["orch"]);
        db.setting_set(&name_key("orch"), &serde_json::json!({"bogus": 1}))
            .await
            .expect("raw");
        let e = db
            .board_channel_shape_of(&who, now)
            .await
            .expect_err("corrupt");
        assert!(
            matches!(&e, SettingsError::CorruptRow(m) if m.contains("board.channel_shape.orch")),
            "{e:?}"
        );
        assert!(
            e.to_string()
                .contains("hylla settings reset board.channel_shape.orch"),
            "{e}"
        );
        db.setting_delete(&name_key("orch")).await.expect("repair");

        db.setting_set(BOARD_CHANNEL_SHAPE_KEY, &serde_json::json!({}))
            .await
            .expect("no base");
        let e = db
            .board_channel_shape_of(&who, now)
            .await
            .expect_err("no base");
        assert!(
            matches!(&e, SettingsError::CorruptRow(m) if m.contains(BOARD_CHANNEL_SHAPE_KEY)),
            "{e:?}"
        );

        db.setting_delete(BOARD_CHANNEL_SHAPE_KEY)
            .await
            .expect("remove");
        db.board_channel_shape_set(&who, ChannelShapeWrite::Permanent(ChannelShape::Full))
            .await
            .expect("own row");
        let e = db
            .board_channel_shape_of(&who, now)
            .await
            .expect_err("absent");
        assert!(
            matches!(e, SettingsError::Undeclared { key, .. } if key == BOARD_CHANNEL_SHAPE_KEY),
            "{e:?}"
        );
        assert!(
            e.to_string()
                .contains("hylla settings reset board.channel_shape"),
            "{e}"
        );
    }

    /// An end UTC cannot hold is a refusal on every read, never a panic: a row
    /// is hand-editable, and the watcher reads it while the session runs. The
    /// last moment UTC can say is the control.
    #[tokio::test]
    async fn a_far_end_until_is_a_corrupt_row_naming_its_key() {
        let db = seeded().await;
        let key = name_key("orch");
        db.setting_set(
            &key,
            &serde_json::json!({
                "timed": {"mode": "full", "until": "9999-12-31T23:59:59-01:00"},
            }),
        )
        .await
        .expect("raw");
        let refusals = [
            db.board_channel_shape_row(&key).await.map(|_| ()),
            db.board_channel_shape_name_rows().await.map(|_| ()),
            db.board_channel_shape_of(&names(&["orch"]), at(NOW))
                .await
                .map(|_| ()),
        ];
        for refusal in refusals {
            let e = refusal.expect_err("past what UTC can say");
            assert!(
                matches!(&e, SettingsError::CorruptRow(m) if m.contains(&key)),
                "{e:?}"
            );
        }
        let last: TimedShape = serde_json::from_value(serde_json::json!({
            "mode": "full", "until": "9999-12-31T23:59:59Z",
        }))
        .expect("the control is in range");
        assert_eq!(last.until.year(), 9999);
    }

    /// An end that moves to a year no stored date can say parses and counts as
    /// lapsed, but every show of the row would stop on it, so it is refused at the
    /// read, naming the row. The first moment of year 0 is the control.
    #[tokio::test]
    async fn an_end_whose_utc_year_no_stored_date_can_say_is_a_corrupt_row_naming_its_key() {
        let db = seeded().await;
        let key = name_key("orch");
        db.setting_set(
            &key,
            &serde_json::json!({
                "base": {"mode": "preview", "preview_chars": 5},
                "timed": {"mode": "full", "until": "0000-01-01T00:00:00+23:59"},
            }),
        )
        .await
        .expect("raw");
        let refusals = [
            db.board_channel_shape_row(&key).await.map(|_| ()),
            db.board_channel_shape_name_rows().await.map(|_| ()),
            db.board_channel_shape_of(&names(&["orch"]), at(NOW))
                .await
                .map(|_| ()),
        ];
        for refusal in refusals {
            let e = refusal.expect_err("a year below 0 in UTC");
            assert!(
                matches!(&e, SettingsError::CorruptRow(m) if m.contains(&key)),
                "{e:?}"
            );
        }
        let first: BoardChannelShape = serde_json::from_value(serde_json::json!({
            "timed": {"mode": "full", "until": "0000-01-01T23:59:00+23:59"},
        }))
        .expect("the control is year 0 in UTC");
        serde_json::to_value(first).expect("the control formats");
    }

    /// A row is an object. An array would read by position, past
    /// `deny_unknown_fields`, as a shape nobody wrote; the same holds for its parts.
    /// An empty object and a null part are rows the type has always read.
    #[tokio::test]
    async fn a_row_that_is_not_an_object_is_a_corrupt_row_naming_its_key() {
        let db = seeded().await;
        let key = name_key("orch");
        for bad in [
            serde_json::json!([]),
            serde_json::json!([{"mode": "preview", "preview_chars": 5}]),
            serde_json::json!([null, {"mode": "full", "until": LATER}]),
            serde_json::json!({"base": ["preview", 5]}),
            serde_json::json!({"timed": ["full", null, LATER]}),
        ] {
            db.setting_set(&key, &bad).await.expect("raw");
            let refusals = [
                db.board_channel_shape_row(&key).await.map(|_| ()),
                db.board_channel_shape_name_rows().await.map(|_| ()),
                db.board_channel_shape_of(&names(&["orch"]), at(NOW))
                    .await
                    .map(|_| ()),
            ];
            for refusal in refusals {
                let e = refusal.expect_err("not an object");
                assert!(
                    matches!(&e, SettingsError::CorruptRow(m) if m.contains(&key)),
                    "{bad}: {e:?}"
                );
            }
        }
        for good in [
            serde_json::json!({}),
            serde_json::json!({"base": null, "timed": null}),
        ] {
            db.setting_set(&key, &good).await.expect("raw");
            assert_eq!(
                db.board_channel_shape_row(&key).await.expect("read"),
                Some(BoardChannelShape::default()),
                "{good}"
            );
        }
    }

    /// A timed value ends on the base and the length the base declared, never
    /// its own.
    #[tokio::test]
    async fn a_timed_value_returns_to_the_base_and_its_chars() {
        let db = seeded().await;
        let who = names(&["orch"]);
        db.board_channel_shape_set(&who, ChannelShapeWrite::Permanent(preview(200)))
            .await
            .expect("base");
        db.board_channel_shape_set(&who, ChannelShapeWrite::Timed(timed(preview(80), LATER)))
            .await
            .expect("timed");
        let read = |now| db.board_channel_shape_of(&who, now);
        assert_eq!(read(at(NOW)).await.expect("read").shape, preview(80));
        let after = read(at(LATER)).await.expect("read");
        assert_eq!(after.shape, preview(200));
        assert_eq!(after.source, ChannelShapeSource::NameBase);
    }

    /// Asking for a shape for good ends a timed one, so it cannot keep cutting
    /// after someone asked for the whole text.
    #[tokio::test]
    async fn a_permanent_write_clears_a_timed_shape() {
        let db = seeded().await;
        let who = names(&["orch"]);
        db.board_channel_shape_set(&who, ChannelShapeWrite::Timed(timed(preview(5), LATER)))
            .await
            .expect("timed");
        db.board_channel_shape_set(&who, ChannelShapeWrite::Permanent(ChannelShape::Full))
            .await
            .expect("permanent");
        let read = db
            .board_channel_shape_of(&who, at(NOW))
            .await
            .expect("read");
        assert_eq!(read.shape, ChannelShape::Full);
        assert_eq!(read.source, ChannelShapeSource::NameBase);
        assert_eq!(
            db.board_channel_shape_row(&name_key("orch"))
                .await
                .expect("row")
                .and_then(|row| row.timed),
            None
        );
    }

    /// `default` removes the row under every name, so no older name's row can
    /// take over, and the session follows a later change to the default.
    #[tokio::test]
    async fn default_gives_the_row_back_for_every_name() {
        let db = seeded().await;
        let who = names(&["orch", "orchestrator"]);
        for name in ["orch", "orchestrator"] {
            db.board_channel_shape_set(&names(&[name]), ChannelShapeWrite::Permanent(preview(9)))
                .await
                .expect("row");
        }
        assert_eq!(db.board_channel_shape_clear(&who).await.expect("clear"), 2);
        let read = db
            .board_channel_shape_of(&who, at(NOW))
            .await
            .expect("read");
        assert_eq!(read.row, None);
        assert_eq!(read.source, ChannelShapeSource::DefaultBase);
        db.setting_set(
            BOARD_CHANNEL_SHAPE_KEY,
            &serde_json::to_value(BoardChannelShape {
                base: Some(preview(33)),
                timed: None,
            })
            .expect("row"),
        )
        .await
        .expect("default");
        assert_eq!(
            db.board_channel_shape_of(&who, at(NOW))
                .await
                .expect("read")
                .shape,
            preview(33)
        );
        assert_eq!(db.board_channel_shape_clear(&who).await.expect("clear"), 0);
    }

    /// A first timed write makes no base, so the session follows the default
    /// after the end; a second replaces the first whole.
    #[tokio::test]
    async fn a_timed_write_makes_no_base_and_a_second_replaces_the_first() {
        let db = seeded().await;
        let who = names(&["orch"]);
        db.board_channel_shape_set(&who, ChannelShapeWrite::Timed(timed(preview(5), LATER)))
            .await
            .expect("first");
        let row = db
            .board_channel_shape_row(&name_key("orch"))
            .await
            .expect("row")
            .expect("written");
        assert_eq!(row.base, None, "no copy of the default is frozen");
        let sooner = "2026-11-01T12:30:00Z";
        db.board_channel_shape_set(&who, ChannelShapeWrite::Timed(timed(preview(7), sooner)))
            .await
            .expect("second");
        let row = db
            .board_channel_shape_row(&name_key("orch"))
            .await
            .expect("row")
            .expect("written");
        assert_eq!(row.timed, Some(timed(preview(7), sooner)), "never stacked");
        assert_eq!(
            db.board_channel_shape_of(&who, at(sooner))
                .await
                .expect("read")
                .source,
            ChannelShapeSource::DefaultBase,
            "the shorter end holds: the first timer does not come back"
        );
    }

    /// A session renamed since its row was written keeps that row's base
    /// through a timed write, as a timed write leaves the base alone.
    #[tokio::test]
    async fn a_timed_write_keeps_the_base_an_older_name_held() {
        let db = seeded().await;
        db.board_channel_shape_set(
            &names(&["orchestrator"]),
            ChannelShapeWrite::Permanent(preview(200)),
        )
        .await
        .expect("old row");
        let who = names(&["orch", "orchestrator"]);
        db.board_channel_shape_set(&who, ChannelShapeWrite::Timed(timed(preview(80), LATER)))
            .await
            .expect("timed");
        assert_eq!(
            db.board_channel_shape_of(&who, at(LATER))
                .await
                .expect("read")
                .shape,
            preview(200)
        );
    }

    /// A write goes on the current name's row, and an older name's row stays.
    #[tokio::test]
    async fn a_write_lands_on_the_current_name_and_leaves_the_older_row() {
        let db = seeded().await;
        let old = BoardChannelShape {
            base: Some(preview(200)),
            timed: None,
        };
        db.setting_set(
            "board.channel_shape.orchestrator",
            &serde_json::to_value(old).expect("row"),
        )
        .await
        .expect("old row");
        db.board_channel_shape_set(
            &names(&["orch", "orchestrator"]),
            ChannelShapeWrite::Timed(timed(preview(80), LATER)),
        )
        .await
        .expect("timed");
        let written = db
            .board_channel_shape_row("board.channel_shape.orch")
            .await
            .expect("read")
            .expect("a new row");
        assert_eq!(written.base, Some(preview(200)));
        assert_eq!(
            db.board_channel_shape_row("board.channel_shape.orchestrator")
                .await
                .expect("read"),
            Some(old)
        );
    }

    /// Lengths read as a person says them, in the largest whole unit, with
    /// nothing rounded.
    #[test]
    fn a_length_reads_in_the_largest_whole_unit() {
        for (seconds, words) in [
            (0, "0 seconds"),
            (1, "1 second"),
            (45, "45 seconds"),
            (59, "59 seconds"),
            (60, "1 minute"),
            (90, "90 seconds"),
            (120, "2 minutes"),
            (600, "10 minutes"),
            (3_599, "3599 seconds"),
            (3_600, "1 hour"),
            (3_601, "3601 seconds"),
            (5_400, "90 minutes"),
            (7_200, "2 hours"),
            (86_400, "1 day"),
            (90_000, "25 hours"),
            (172_800, "2 days"),
            (604_800, "7 days"),
        ] {
            assert_eq!(length_words(seconds), words, "{seconds}");
        }
    }

    #[test]
    fn a_shape_reads_in_words_with_its_unit() {
        assert_eq!(shape_words(ChannelShape::Full), "whole items");
        assert_eq!(
            shape_words(preview(200)),
            "first line only, up to 200 characters"
        );
        assert_eq!(
            shape_words(preview(1)),
            "first line only, up to 1 character"
        );
    }

    fn line(setting: &str, field: &str) -> ShownChange {
        ShownChange {
            setting: setting.to_owned(),
            field: field.to_owned(),
            from: None,
            to: None,
        }
    }

    /// One shape row is one setting to a person, however many fields move. Every
    /// other line still counts as it did.
    #[test]
    fn a_shape_row_counts_once_and_other_lines_count_each() {
        const ROW: &str = "settings · board.channel_shape.orch";
        let shape = [
            line(ROW, "value.timed.mode"),
            line(ROW, "value.timed.preview_chars"),
            line(ROW, "value.timed.until"),
        ];
        assert_eq!(changes_counted(&shape), 1);
        assert_eq!(
            changes_counted(&[
                line("settings · board.attachment_limits", "value.max_bytes"),
                line("settings · board.attachment_limits", "value.other"),
            ]),
            2
        );
        let mut both = shape.to_vec();
        both.push(line(
            "settings · board.channel_shape.planner",
            "value.base.mode",
        ));
        both.push(line("agent routes · summarize", "argv"));
        assert_eq!(changes_counted(&both), 3);
    }

    fn decided(approved: bool, comment: Option<&str>) -> DecidedRequest {
        DecidedRequest {
            request: "q".to_owned(),
            approved,
            comment: comment.map(str::to_owned),
            changed: 0,
            decided_at: NOW.to_owned(),
            recipients: None,
        }
    }

    /// Only a refused yes on a shape row reads as one. A person who types the
    /// same words on another setting has denied that setting.
    #[test]
    fn only_a_refused_yes_on_a_shape_row_reads_as_refused() {
        let shape = [line(
            "settings · board.channel_shape.orch",
            "value.timed.mode",
        )];
        let other = [line(
            "settings · board.attachment_limits",
            "value.max_bytes",
        )];
        let refusal = Some(
            "This asked for a time that has ended, so nothing changed. The asker can ask again.",
        );
        assert!(timed_ask_refused(&decided(false, refusal), &shape));
        assert!(!timed_ask_refused(&decided(false, refusal), &other));
        assert!(!timed_ask_refused(&decided(false, Some("No.")), &shape));
        assert!(!timed_ask_refused(&decided(true, refusal), &shape));
    }

    fn ask(before: Option<BoardChannelShape>, after: Option<BoardChannelShape>) -> ChannelShapeAsk {
        ChannelShapeAsk {
            key: "board.channel_shape.orch".to_owned(),
            before,
            after,
        }
    }

    /// The end is exclusive, as it is for the shape itself: at the end the time is
    /// over. A timed shape the row already held is not what this request asks.
    #[test]
    fn an_ask_has_ended_from_its_end_on_and_only_for_a_time_it_asks() {
        let row = BoardChannelShape {
            base: None,
            timed: Some(timed(preview(80), LATER)),
        };
        let asked = ask(None, Some(row));
        assert!(!asked.ended_at(at(NOW)));
        assert!(!asked.ended_at(at("2026-11-01T12:59:59Z")));
        assert!(asked.ended_at(at(LATER)));
        assert!(asked.ended_at(at("2026-11-01T13:00:01Z")));
        let base_only = BoardChannelShape {
            base: Some(preview(5)),
            ..row
        };
        assert!(!ask(Some(row), Some(base_only)).ended_at(at(LATER)));
        assert!(!ask(Some(row), None).ended_at(at(LATER)));
        assert!(
            !ask(
                None,
                Some(BoardChannelShape {
                    base: Some(preview(5)),
                    timed: None,
                })
            )
            .ended_at(at(LATER))
        );
    }

    /// What the person reads for a timed ask: what holds, what it would be, and
    /// what comes back at the end, from the row's base or else the default.
    #[tokio::test]
    async fn the_person_reads_what_holds_what_would_and_what_returns() {
        let db = seeded().await;
        let timed_row = |base| BoardChannelShape {
            base,
            timed: Some(timed(preview(200), LATER)),
        };
        let words = db
            .channel_shape_ask_words(&ask(None, Some(timed_row(None))), Some(600), at(NOW))
            .await
            .expect("words");
        assert_eq!(words.setting, "settings · board.channel_shape.orch");
        assert_eq!(words.name, "How board items reach orch");
        assert_eq!(
            words.sentence(),
            "Now: whole items. Would be: first line only, up to 200 characters."
        );
        assert_eq!(
            words.timed,
            Some(TimedAskWords {
                session: "orch".to_owned(),
                length: "10 minutes".to_owned(),
                until: LATER.to_owned(),
                returns_to: "whole items".to_owned(),
            })
        );
        assert_eq!(
            words.timed.expect("timed").line_in_utc(),
            "For 10 minutes from when orch asked, until 2026-11-01 13:00:00 UTC. Then it goes \
             back to whole items."
        );

        let base = db
            .channel_shape_ask_words(
                &ask(None, Some(timed_row(Some(preview(40))))),
                Some(45),
                at(NOW),
            )
            .await
            .expect("words")
            .timed
            .expect("timed");
        assert_eq!(base.returns_to, "first line only, up to 40 characters");
        assert_eq!(base.length, "45 seconds");

        db.setting_set(
            BOARD_CHANNEL_SHAPE_KEY,
            &serde_json::json!({"base": {"mode": "preview", "preview_chars": 33}}),
        )
        .await
        .expect("edit the default");
        let default = db
            .channel_shape_ask_words(&ask(None, Some(timed_row(None))), None, at(NOW))
            .await
            .expect("words");
        assert_eq!(
            default.sentence(),
            "Now: first line only, up to 33 characters. Would be: first line only, up to 200 \
             characters."
        );
        let default = default.timed.expect("timed");
        assert_eq!(default.returns_to, "first line only, up to 33 characters");
        assert_eq!(default.length, "a set time");
    }

    /// What holds is walked as the wire walks it: the older name's row counts,
    /// and an ask for good says no end.
    #[tokio::test]
    async fn the_person_reads_an_older_names_row_and_no_end_on_an_ask_for_good() {
        let db = seeded().await;
        db.setting_set(
            "board.channel_shape.orchestrator",
            &serde_json::json!({"base": {"mode": "preview", "preview_chars": 7}}),
        )
        .await
        .expect("old row");
        db.setting_set(
            "board.aliases",
            &serde_json::json!({"aliases": {"orchestrator": "orch"}}),
        )
        .await
        .expect("aliases");
        let words = db
            .channel_shape_ask_words(
                &ask(
                    None,
                    Some(BoardChannelShape {
                        base: Some(ChannelShape::Full),
                        timed: None,
                    }),
                ),
                None,
                at(NOW),
            )
            .await
            .expect("words");
        assert_eq!(
            words.sentence(),
            "Now: first line only, up to 7 characters. Would be: whole items."
        );
        assert_eq!(words.timed, None);
    }

    /// The row a person reads in a request is flat, and it reads back as what
    /// was written; a time in another offset is held in UTC.
    #[test]
    fn a_row_reads_back_as_written_and_is_flat() {
        let row = BoardChannelShape {
            base: Some(ChannelShape::Full),
            timed: Some(timed(preview(80), LATER)),
        };
        let json = serde_json::to_value(row).expect("row");
        assert_eq!(
            json,
            serde_json::json!({
                "base": {"mode": "full"},
                "timed": {"mode": "preview", "preview_chars": 80, "until": LATER},
            })
        );
        assert_eq!(
            serde_json::from_value::<BoardChannelShape>(json).expect("back"),
            row
        );
        let offset: TimedShape = serde_json::from_value(serde_json::json!({
            "mode": "full", "until": "2026-11-01T14:00:00+01:00",
        }))
        .expect("an offset");
        assert_eq!(offset.until, at(LATER));
        assert_eq!(offset.until.offset(), UtcOffset::UTC);
        for bad in [
            serde_json::json!({"mode": "full", "until": "soon"}),
            serde_json::json!({"mode": "full"}),
            serde_json::json!({"mode": "preview", "until": LATER}),
            serde_json::json!({"mode": "full", "until": LATER, "extra": 1}),
        ] {
            assert!(
                serde_json::from_value::<TimedShape>(bad.clone()).is_err(),
                "{bad}"
            );
        }
        // A word the code does not read could be a setting a person believes holds.
        let stray = serde_json::json!({"base": {"mode": "full", "extra": 1}});
        assert!(
            serde_json::from_value::<BoardChannelShape>(stray.clone()).is_err(),
            "{stray}"
        );
    }
}
