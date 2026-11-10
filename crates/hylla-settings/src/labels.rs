//! The person's words for every setting an agent may ask to change: the one
//! place a setting's name, where it lives in Settings, and how its value reads
//! are written down.
//!
//! The request card on the desktop and the phone, the question pushed to the
//! phone, the answer a denial sends back, a stale refusal, the request card's
//! title and the Settings window's own rows all take their words from here, so
//! one setting has one name wherever a person or an agent meets it. The app
//! reads the table as `app/src/settings/settingLabels.json`, which
//! [`app_json`] writes and a test holds equal to it.

use serde::Serialize;
use time::format_description::well_known::Rfc3339;
use time::{OffsetDateTime, UtcOffset};

use crate::change_set::ShownChange;

/// How a stored value reads.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ValueWords {
    /// As stored.
    Plain,
    /// A size in bytes: "5 MB", "512 KB", "1,000 bytes".
    Bytes,
    /// A whole number of days: "1 day", "7 days".
    Days,
    /// A switch: "On" or "Off".
    OnOff,
    /// A model slot's id, read as the slot's name: "Content embedding model".
    ModelSlot,
    /// A time in milliseconds: "1 second", "250 milliseconds".
    Millis,
    /// How a board item goes out: "Whole text" or "First line only".
    ChannelForm,
    /// A moment: "2026-11-01 12:30:00 UTC".
    Moment,
}

/// One field of one setting as the Settings window names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct FieldLabel {
    /// The app's handle for it, stable across wording changes.
    pub id: &'static str,
    /// The field inside the stored value, as a change names it.
    pub field: &'static str,
    /// Its name.
    pub name: &'static str,
    /// How its value reads.
    pub value: ValueWords,
}

/// One setting the Settings window shows, by its `settings` key.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SettingLabel {
    /// The `settings` row's key.
    pub key: &'static str,
    /// The setting as a whole, where a sentence names it once.
    pub name: &'static str,
    /// The Settings tab it is on.
    pub tab: SettingsTab,
    /// Each field the window shows a row for.
    pub fields: &'static [FieldLabel],
}

/// A Settings window tab a setting lives on, with the tab's name.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct SettingsTab {
    /// The app's id for the tab.
    pub id: &'static str,
    /// The tab's name as the window shows it.
    pub name: &'static str,
}

const BOARD: SettingsTab = SettingsTab {
    id: "board",
    name: "Board",
};
const MODELS: SettingsTab = SettingsTab {
    id: "models",
    name: "Models",
};
const PAIRING: SettingsTab = SettingsTab {
    id: "pairing",
    name: "Pairing",
};
const HARNESS: SettingsTab = SettingsTab {
    id: "harness",
    name: "Harnesses",
};
const PROMPTS: SettingsTab = SettingsTab {
    id: "prompts",
    name: "Prompts",
};

/// The attachment size limit's name, which messages about a file too large
/// to attach tell the person to change.
pub const ATTACHMENT_LIMIT_NAME: &str = "Largest attachment";

/// Every setting the Settings window names, with each field it shows.
pub const SETTING_LABELS: &[SettingLabel] = &[
    SettingLabel {
        key: crate::ATTACHMENT_LIMITS_KEY,
        name: ATTACHMENT_LIMIT_NAME,
        tab: BOARD,
        fields: &[FieldLabel {
            id: "attachmentLimit",
            field: "value.max_bytes",
            name: ATTACHMENT_LIMIT_NAME,
            value: ValueWords::Bytes,
        }],
    },
    SettingLabel {
        key: crate::BOARD_DELIVERY_KEY,
        name: "Board delivery",
        tab: BOARD,
        fields: &[
            FieldLabel {
                id: "boardDeliveryStates",
                field: "value.skip_states",
                name: "Skip card states",
                value: ValueWords::Plain,
            },
            FieldLabel {
                id: "boardDeliveryColumns",
                field: "value.skip_columns",
                name: "Skip columns",
                value: ValueWords::Plain,
            },
        ],
    },
    SettingLabel {
        key: crate::BOARD_SESSIONS_KEY,
        name: "Sessions listed for",
        tab: BOARD,
        fields: &[FieldLabel {
            id: "boardSessions",
            field: "value.shown_days",
            name: "Sessions listed for",
            value: ValueWords::Days,
        }],
    },
    SettingLabel {
        key: crate::BOARD_SEARCH_KEY,
        name: "Search by meaning",
        tab: BOARD,
        fields: &[
            FieldLabel {
                id: "boardSearchOn",
                field: "value.embeddings",
                name: "Search by meaning",
                value: ValueWords::OnOff,
            },
            FieldLabel {
                id: "boardSearchModel",
                field: "value.embedding_model",
                name: "Meaning model",
                value: ValueWords::ModelSlot,
            },
            FieldLabel {
                id: "boardSearchCloseness",
                field: "value.similarity_threshold",
                name: "Closeness needed",
                value: ValueWords::Plain,
            },
            FieldLabel {
                id: "boardSearchKeywordWeight",
                field: "value.keyword_weight",
                name: "Weight of words in mixed search",
                value: ValueWords::Plain,
            },
            FieldLabel {
                id: "boardSearchVectorWeight",
                field: "value.vector_weight",
                name: "Weight of meaning in mixed search",
                value: ValueWords::Plain,
            },
        ],
    },
];

/// Settings no Settings window row shows, each with its name and its fields'
/// names: a request names them in these words and gives no place for them.
pub const UNSHOWN_SETTING_LABELS: &[(&str, &str, &[FieldLabel])] = &[
    (
        crate::BOARD_SYNC_KEY,
        "Board updates",
        &[
            FieldLabel {
                id: "boardSyncCheckEvery",
                field: "value.mark_poll_ms",
                name: "How often an open board checks for changes",
                value: ValueWords::Millis,
            },
            FieldLabel {
                id: "boardSyncArchivedPage",
                field: "value.archived_page_bytes",
                name: "Size of each page of archived cards",
                value: ValueWords::Bytes,
            },
        ],
    ),
    (
        crate::BOARD_QUEUE_KEY,
        "Work queue",
        &[
            FieldLabel {
                id: "boardQueueStates",
                field: "value.states",
                name: "Work states and meanings",
                value: ValueWords::Plain,
            },
            FieldLabel {
                id: "boardQueueEligibleColumns",
                field: "value.eligible_columns",
                name: "Columns ready for work",
                value: ValueWords::Plain,
            },
            FieldLabel {
                id: "boardQueueReleasedColumns",
                field: "value.released_columns",
                name: "Columns that release waiting work",
                value: ValueWords::Plain,
            },
            FieldLabel {
                id: "boardQueueQuietSeconds",
                field: "value.quiet_seconds",
                name: "Seconds before an owner counts as quiet",
                value: ValueWords::Plain,
            },
            FieldLabel {
                id: "boardQueueOwedCheckSeconds",
                field: "value.owed_check_seconds",
                name: "Seconds between a session's checks for owed work",
                value: ValueWords::Plain,
            },
            FieldLabel {
                id: "boardQueueTriggers",
                field: "value.triggers",
                name: "Events that hand out work",
                value: ValueWords::Plain,
            },
            FieldLabel {
                id: "boardQueueWritesAs",
                field: "value.writes_as",
                name: "Name used to hand over work",
                value: ValueWords::Plain,
            },
            FieldLabel {
                id: "boardQueueHoldsBy",
                field: "value.holds_by",
                name: "Name that sets and lifts holds",
                value: ValueWords::Plain,
            },
        ],
    ),
];

/// Stored tables whose rows the Settings window lists on one tab.
const TABLE_TABS: &[(&str, SettingsTab)] = &[
    ("harness_profiles", HARNESS),
    ("prompt_templates", PROMPTS),
    ("prompt_profiles", PROMPTS),
];

/// The `settings` keys every model slot's row begins with.
const MODEL_SLOT_PREFIX: &str = "models.";

/// Each field of a model slot's row as the Settings window's Models tab
/// names it. The window reads its labels from here, so a request names a
/// field as the window does. `id` is the field's own name in the row.
pub const MODEL_SLOT_FIELDS: &[FieldLabel] = &[
    FieldLabel {
        id: "model",
        field: "value.model",
        name: "Model",
        value: ValueWords::Plain,
    },
    FieldLabel {
        id: "reasoning_effort",
        field: "value.reasoning_effort",
        name: "Reasoning effort",
        value: ValueWords::Plain,
    },
    FieldLabel {
        id: "fallback_policy",
        field: "value.fallback_policy",
        name: "Fallback policy",
        value: ValueWords::Plain,
    },
    FieldLabel {
        id: "max_input_tokens",
        field: "value.max_input_tokens",
        name: "Max input tokens",
        value: ValueWords::Plain,
    },
    FieldLabel {
        id: "max_batch_tokens",
        field: "value.max_batch_tokens",
        name: "Max batch tokens",
        value: ValueWords::Plain,
    },
    FieldLabel {
        id: "max_batch_items",
        field: "value.max_batch_items",
        name: "Max batch items",
        value: ValueWords::Plain,
    },
    FieldLabel {
        id: "max_batch_bytes",
        field: "value.max_batch_bytes",
        name: "Max batch size",
        value: ValueWords::Bytes,
    },
    FieldLabel {
        id: "margin",
        field: "value.margin",
        name: "Margin",
        value: ValueWords::Plain,
    },
    FieldLabel {
        id: "tokenizer",
        field: "value.tokenizer",
        name: "Tokenizer",
        value: ValueWords::Plain,
    },
    FieldLabel {
        id: "embedding_dim",
        field: "value.embedding_dim",
        name: "Embedding size",
        value: ValueWords::Plain,
    },
    FieldLabel {
        id: "request_dimensions",
        field: "value.request_dimensions",
        name: "Ask the model for this size",
        value: ValueWords::OnOff,
    },
];

/// A model slot field's name inside a sentence that already names the slot:
/// "Summaries model · max input tokens". Its model is the slot itself.
fn model_slot_field_words(slot: &str, field: &FieldLabel) -> String {
    if field.field == "value.model" {
        return slot.to_owned();
    }
    let mut chars = field.name.chars();
    let name: String = match chars.next() {
        Some(first) => first.to_lowercase().chain(chars).collect(),
        None => String::new(),
    };
    format!("{slot} · {name}")
}

/// The model slots Hylla itself reads, by their names. Any other slot is
/// named from its id by [`model_slot_words`].
pub const MODEL_SLOTS: &[(&str, &str)] = &[("embed_content", "Content embedding model")];

/// Slot ids the app's copy of [`model_slot_words`] is checked against, each
/// with the name it must give.
const MODEL_SLOT_EXAMPLES: &[&str] = &[
    "embed_content",
    "summaries",
    "probe_act_summaries",
    "_lead",
    "x2",
];

/// Each field of a `board.channel_shape` row, named inside a sentence that
/// already names the row. No Settings window row shows them yet, so these claim
/// no place; a request still reads in words, never as a stored path.
const BOARD_CHANNEL_SHAPE_FIELDS: &[FieldLabel] = &[
    FieldLabel {
        id: "boardChannelBaseForm",
        field: "value.base.mode",
        name: "usual form",
        value: ValueWords::ChannelForm,
    },
    FieldLabel {
        id: "boardChannelBaseChars",
        field: "value.base.preview_chars",
        name: "usual first line length",
        value: ValueWords::Plain,
    },
    FieldLabel {
        id: "boardChannelTimedForm",
        field: "value.timed.mode",
        name: "form for now",
        value: ValueWords::ChannelForm,
    },
    FieldLabel {
        id: "boardChannelTimedChars",
        field: "value.timed.preview_chars",
        name: "first line length for now",
        value: ValueWords::Plain,
    },
    FieldLabel {
        id: "boardChannelTimedUntil",
        field: "value.timed.until",
        name: "for now ends",
        value: ValueWords::Moment,
    },
];

/// The name of a `board.channel_shape` row, the default's or one session's;
/// `None` for any other key.
fn board_channel_shape_words(key: &str) -> Option<String> {
    if key == crate::BOARD_CHANNEL_SHAPE_KEY {
        return Some("How board items reach sessions".to_owned());
    }
    key.strip_prefix(crate::BOARD_CHANNEL_SHAPE_KEY_PREFIX)
        .map(|name| format!("How board items reach {name}"))
}

/// The `settings` keys one row is, the words that name it, and its tab.
const KEY_FAMILIES: &[(&str, &str, SettingsTab)] =
    &[(crate::PHONE_LINK_KEY, "Device link", PAIRING)];

/// A model slot's name: its own, or its id in words: `summaries` reads
/// "Summaries model". Never the id itself.
#[must_use]
pub fn model_slot_words(algo_id: &str) -> String {
    if let Some((_, name)) = MODEL_SLOTS.iter().find(|(id, _)| *id == algo_id) {
        return (*name).to_owned();
    }
    let words = words_of(algo_id);
    if words.is_empty() {
        "Model".to_owned()
    } else {
        format!("{words} model")
    }
}

/// One change as a person reads it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ChangeWords {
    /// The setting's name, with the part of it that changes where the name
    /// alone does not say.
    pub name: String,
    /// The Settings tab it is on, if any.
    pub tab: Option<&'static str>,
    /// Where it is in Settings, e.g. "Settings › Board"; `None` if nowhere.
    pub place: Option<String>,
    /// What it reads now; `None` where it is not set.
    pub from: Option<String>,
    /// What it will read; `None` where it is removed.
    pub to: Option<String>,
}

/// Words from an identifier: `board.claim_policy` reads "Board claim policy".
fn plain(id: &str) -> String {
    words_of(id.strip_prefix("value").unwrap_or(id))
}

/// Words from an identifier, nothing taken off it.
fn words_of(id: &str) -> String {
    let words: Vec<&str> = id
        .split(|c: char| c == '.' || c == '_' || c.is_whitespace())
        .filter(|w| !w.is_empty())
        .collect();
    let joined = words.join(" ");
    let mut chars = joined.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().chain(chars).collect(),
        None => String::new(),
    }
}

/// `setting` as a change names it, `"<table words> · <key>"`, split into
/// its table and its key.
fn split_setting(setting: &str) -> (String, &str) {
    match setting.split_once(" · ") {
        Some((table, key)) => (table.replace(' ', "_"), key),
        None => (setting.replace(' ', "_"), ""),
    }
}

fn place(tab: SettingsTab) -> String {
    format!("Settings › {}", tab.name)
}

/// A count of bytes as the Settings window reads it.
#[must_use]
pub fn bytes_words(bytes: u64) -> String {
    const KB: u64 = 1024;
    const MB: u64 = KB * KB;
    if bytes >= MB && bytes.is_multiple_of(MB) {
        return format!("{} MB", bytes / MB);
    }
    if bytes.is_multiple_of(KB) {
        return format!("{} KB", bytes / KB);
    }
    let digits = bytes.to_string();
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    format!("{grouped} bytes")
}

/// A count of days as the Settings window reads it.
#[must_use]
pub fn days_words(days: u64) -> String {
    if days == 1 {
        "1 day".to_owned()
    } else {
        format!("{days} days")
    }
}

/// A time in milliseconds as a person reads it: a second or more in seconds,
/// so "1.5 seconds" never reads as a four-digit count.
#[must_use]
pub fn millis_words(ms: u64) -> String {
    match ms {
        1000 => "1 second".to_owned(),
        ms if ms >= 1000 => {
            let fraction = format!("{:03}", ms % 1000);
            let fraction = fraction.trim_end_matches('0');
            if fraction.is_empty() {
                format!("{} seconds", ms / 1000)
            } else {
                format!("{}.{fraction} seconds", ms / 1000)
            }
        }
        1 => "1 millisecond".to_owned(),
        ms => format!("{ms} milliseconds"),
    }
}

pub(crate) fn value_words(form: ValueWords, raw: &str) -> String {
    match form {
        ValueWords::Millis => raw.parse().map_or_else(|_| raw.to_owned(), millis_words),
        ValueWords::Plain => raw.to_owned(),
        ValueWords::Bytes => raw.parse().map_or_else(|_| raw.to_owned(), bytes_words),
        ValueWords::Days => raw.parse().map_or_else(|_| raw.to_owned(), days_words),
        ValueWords::OnOff => match raw {
            "true" => "On".to_owned(),
            "false" => "Off".to_owned(),
            other => other.to_owned(),
        },
        ValueWords::ModelSlot => model_slot_words(raw),
        ValueWords::ChannelForm => match raw {
            "full" => "Whole text".to_owned(),
            "preview" => "First line only".to_owned(),
            other => other.to_owned(),
        },
        // A time UTC cannot hold shows as stored, like any other unreadable one:
        // this text reaches the person deciding, so it must never panic.
        ValueWords::Moment => OffsetDateTime::parse(raw, &Rfc3339)
            .ok()
            .and_then(|moment| moment.checked_to_offset(UtcOffset::UTC))
            .map_or_else(
                || raw.to_owned(),
                |utc| {
                    format!(
                        "{:04}-{:02}-{:02} {:02}:{:02}:{:02} UTC",
                        utc.year(),
                        u8::from(utc.month()),
                        utc.day(),
                        utc.hour(),
                        utc.minute(),
                        utc.second()
                    )
                },
            ),
    }
}

/// The setting `setting` names, as a whole: its name and its tab. This is
/// how a sentence names it once, as a stale refusal or a denial does.
#[must_use]
pub fn setting_words(setting: &str) -> (String, Option<SettingsTab>) {
    let (table, key) = split_setting(setting);
    if table == "settings" {
        if let Some(label) = SETTING_LABELS.iter().find(|l| l.key == key) {
            return (label.name.to_owned(), Some(label.tab));
        }
        if let Some(slot) = key.strip_prefix(MODEL_SLOT_PREFIX) {
            return (model_slot_words(slot), Some(MODELS));
        }
        if let Some((_, words, tab)) = KEY_FAMILIES.iter().find(|(k, _, _)| *k == key) {
            return ((*words).to_owned(), Some(*tab));
        }
        if let Some((_, name, _)) = UNSHOWN_SETTING_LABELS.iter().find(|(k, _, _)| *k == key) {
            return ((*name).to_owned(), None);
        }
        if let Some(words) = board_channel_shape_words(key) {
            return (words, None);
        }
        return (plain(key), None);
    }
    let tab = TABLE_TABS
        .iter()
        .find(|(t, _)| *t == table)
        .map(|(_, tab)| *tab);
    if key.is_empty() {
        return (plain(&table), tab);
    }
    (format!("{}: {key}", plain(&table)), tab)
}

/// The `settings` row keyed `key`, named as [`setting_words`] names it.
#[must_use]
pub fn settings_key_words(key: &str) -> String {
    setting_words(&format!("settings · {key}")).0
}

impl ShownChange {
    /// This change as a person reads it.
    #[must_use]
    pub fn words(&self) -> ChangeWords {
        let (table, key) = split_setting(&self.setting);
        let known = (table == "settings")
            .then(|| SETTING_LABELS.iter().find(|l| l.key == key))
            .flatten()
            .and_then(|l| {
                l.fields
                    .iter()
                    .find(|f| f.field == self.field)
                    .map(|f| (f, l.tab))
            });
        if let Some((field, tab)) = known {
            let read = |v: &Option<String>| v.as_deref().map(|v| value_words(field.value, v));
            return ChangeWords {
                name: field.name.to_owned(),
                tab: Some(tab.id),
                place: Some(place(tab)),
                from: read(&self.from),
                to: read(&self.to),
            };
        }
        let unshown = (table == "settings")
            .then(|| UNSHOWN_SETTING_LABELS.iter().find(|(k, _, _)| *k == key))
            .flatten()
            .and_then(|(_, _, fields)| fields.iter().find(|f| f.field == self.field));
        if let Some(field) = unshown {
            let read = |v: &Option<String>| v.as_deref().map(|v| value_words(field.value, v));
            return ChangeWords {
                name: field.name.to_owned(),
                tab: None,
                place: None,
                from: read(&self.from),
                to: read(&self.to),
            };
        }
        let slot_field = (table == "settings")
            .then(|| key.strip_prefix(MODEL_SLOT_PREFIX))
            .flatten()
            .and_then(|slot| {
                MODEL_SLOT_FIELDS
                    .iter()
                    .find(|f| f.field == self.field)
                    .map(|f| (slot, f))
            });
        if let Some((slot, field)) = slot_field {
            let read = |v: &Option<String>| v.as_deref().map(|v| value_words(field.value, v));
            return ChangeWords {
                name: model_slot_field_words(&model_slot_words(slot), field),
                tab: Some(MODELS.id),
                place: Some(place(MODELS)),
                from: read(&self.from),
                to: read(&self.to),
            };
        }
        let channel_shape = (table == "settings")
            .then(|| board_channel_shape_words(key))
            .flatten()
            .and_then(|row| {
                BOARD_CHANNEL_SHAPE_FIELDS
                    .iter()
                    .find(|f| f.field == self.field)
                    .map(|f| (row, f))
            });
        if let Some((row, field)) = channel_shape {
            let read = |v: &Option<String>| v.as_deref().map(|v| value_words(field.value, v));
            return ChangeWords {
                name: format!("{row} · {}", field.name),
                tab: None,
                place: None,
                from: read(&self.from),
                to: read(&self.to),
            };
        }
        let (setting, tab) = setting_words(&self.setting);
        let part = if self.field == "entry" {
            String::new()
        } else {
            plain(&self.field).to_lowercase()
        };
        // A switch reads On or Off wherever it is.
        let read = |v: &Option<String>| {
            v.as_deref().map(|v| {
                if self.field.ends_with("enabled") {
                    value_words(ValueWords::OnOff, v)
                } else {
                    v.to_owned()
                }
            })
        };
        ChangeWords {
            name: if part.is_empty() {
                setting
            } else {
                format!("{setting} · {part}")
            },
            tab: tab.map(|t| t.id),
            place: tab.map(place),
            from: read(&self.from),
            to: read(&self.to),
        }
    }
}

/// The table as the app reads it: every field the Settings window shows, by
/// its id, and every tab a setting is on.
#[must_use]
pub fn app_json() -> String {
    let mut fields = serde_json::Map::new();
    let mut tabs = serde_json::Map::new();
    for label in SETTING_LABELS {
        tabs.insert(label.tab.id.to_owned(), label.tab.name.into());
        for field in label.fields {
            fields.insert(
                field.id.to_owned(),
                serde_json::json!({
                    "key": label.key,
                    "field": field.field,
                    "name": field.name,
                    "tab": label.tab.id,
                    "value": field.value,
                }),
            );
        }
    }
    tabs.insert(MODELS.id.to_owned(), MODELS.name.into());
    for (_, _, tab) in KEY_FAMILIES {
        tabs.insert(tab.id.to_owned(), tab.name.into());
    }
    for (_, tab) in TABLE_TABS {
        tabs.insert(tab.id.to_owned(), tab.name.into());
    }
    let models: serde_json::Map<String, serde_json::Value> = MODEL_SLOTS
        .iter()
        .map(|(id, name)| ((*id).to_owned(), (*name).into()))
        .collect();
    let model_examples: serde_json::Map<String, serde_json::Value> = MODEL_SLOT_EXAMPLES
        .iter()
        .map(|id| ((*id).to_owned(), model_slot_words(id).into()))
        .collect();
    let model_fields: serde_json::Map<String, serde_json::Value> = MODEL_SLOT_FIELDS
        .iter()
        .map(|f| (f.id.to_owned(), f.name.into()))
        .collect();
    let mut out = serde_json::to_string_pretty(&serde_json::json!({
        "generated_by": "crates/hylla-settings/src/labels.rs; do not edit",
        "fields": fields,
        "tabs": tabs,
        "models": models,
        "model_fields": model_fields,
        "model_name_examples": model_examples,
    }))
    .unwrap_or_else(|e| unreachable!("a map of strings serializes: {e}"));
    out.push('\n');
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn change(setting: &str, field: &str, from: Option<&str>, to: Option<&str>) -> ChangeWords {
        ShownChange {
            setting: setting.to_owned(),
            field: field.to_owned(),
            from: from.map(str::to_owned),
            to: to.map(str::to_owned),
        }
        .words()
    }

    #[test]
    fn a_setting_the_window_shows_reads_by_its_own_name_place_and_value_words() {
        assert_eq!(
            change(
                "settings · board.search",
                "value.embeddings",
                Some("false"),
                Some("true")
            ),
            ChangeWords {
                name: "Search by meaning".to_owned(),
                tab: Some("board"),
                place: Some("Settings › Board".to_owned()),
                from: Some("Off".to_owned()),
                to: Some("On".to_owned()),
            }
        );
        let limit = change(
            "settings · board.attachment_limits",
            "value.max_bytes",
            None,
            Some("5242880"),
        );
        assert_eq!(
            (limit.name.as_str(), limit.from, limit.to.as_deref()),
            ("Largest attachment", None, Some("5 MB"))
        );
        let days = change(
            "settings · board.sessions",
            "value.shown_days",
            Some("1"),
            Some("9"),
        );
        assert_eq!(
            (days.from.as_deref(), days.to.as_deref()),
            (Some("1 day"), Some("9 days"))
        );
        // The model board search reads is named as its slot is, never by id.
        let model = change(
            "settings · board.search",
            "value.embedding_model",
            None,
            Some("embed_content"),
        );
        assert_eq!(
            (model.name.as_str(), model.to.as_deref()),
            ("Meaning model", Some("Content embedding model"))
        );
    }

    #[test]
    fn a_model_slot_reads_by_its_name_never_its_id() {
        assert_eq!(model_slot_words("embed_content"), "Content embedding model");
        assert_eq!(model_slot_words("summaries"), "Summaries model");
        assert_eq!(model_slot_words("values_x"), "Values x model");
        assert_eq!(model_slot_words("_"), "Model");
        for (id, _) in MODEL_SLOTS {
            assert!(!model_slot_words(id).contains('_'), "{id}");
            let set = change(
                &format!("settings · models.{id}"),
                "value.model",
                None,
                Some("m"),
            );
            assert!(!set.name.contains(id), "{set:?}");
            assert!(!set.name.contains('_'), "{set:?}");
            assert_eq!(set.place.as_deref(), Some("Settings › Models"));
        }
    }

    /// A model slot's fields read as the Models tab labels them: its model
    /// is the slot itself, never "model · model", and no field reads by its
    /// stored name.
    #[test]
    fn a_model_slot_field_reads_as_the_models_tab_names_it() {
        let model = change(
            "settings · models.summaries",
            "value.model",
            Some("a/old"),
            Some("a/new"),
        );
        assert_eq!(model.name, "Summaries model");
        assert_eq!(model.place.as_deref(), Some("Settings › Models"));
        assert_eq!(model.to.as_deref(), Some("a/new"));
        let width = change(
            "settings · models.embed_content",
            "value.embedding_dim",
            None,
            Some("1536"),
        );
        assert_eq!(width.name, "Content embedding model · embedding size");
        let asks = change(
            "settings · models.embed_content",
            "value.request_dimensions",
            None,
            Some("true"),
        );
        assert_eq!(
            (asks.name.as_str(), asks.to.as_deref()),
            (
                "Content embedding model · ask the model for this size",
                Some("On")
            )
        );
        let bytes = change(
            "settings · models.embed_content",
            "value.max_batch_bytes",
            None,
            Some("1048576"),
        );
        assert_eq!(bytes.to.as_deref(), Some("1 MB"));
        // Every field a slot's row can hold has a label.
        let whole = hylla_config::AlgoModelSetting {
            model: "m".to_owned(),
            reasoning_effort: Some("low".to_owned()),
            max_input_tokens: Some(1),
            max_batch_tokens: Some(1),
            max_batch_items: Some(1),
            max_batch_bytes: Some(1),
            embedding_dim: Some(1),
            request_dimensions: Some(true),
            tokenizer: Some("t".to_owned()),
            fallback_policy: Some("reject".to_owned()),
            margin: Some(1),
        };
        let serde_json::Value::Object(row) = serde_json::to_value(&whole).expect("serializes")
        else {
            panic!("a row is an object");
        };
        let labelled: Vec<&str> = MODEL_SLOT_FIELDS.iter().map(|f| f.id).collect();
        let held: Vec<&str> = row.keys().map(String::as_str).collect();
        assert_eq!(
            {
                let mut l = labelled.clone();
                l.sort_unstable();
                l
            },
            {
                let mut h = held.clone();
                h.sort_unstable();
                h
            }
        );
        for field in MODEL_SLOT_FIELDS {
            let id = field.field.strip_prefix("value.").expect("a value field");
            assert_eq!(field.id, id, "the app keys a field by its name in the row");
            let words = change("settings · models.summaries", field.field, None, Some("1"));
            assert!(
                !words.name.contains("model · model")
                    && !words.name.contains('_')
                    && !words.name.contains(" dim"),
                "{words:?}"
            );
        }
    }

    #[test]
    fn a_setting_with_no_window_row_reads_in_words_never_as_a_raw_path() {
        let model = change(
            "settings · models.summaries",
            "value.max_input_tokens",
            Some("8192"),
            Some("4096"),
        );
        assert_eq!(model.name, "Summaries model · max input tokens");
        assert_eq!(model.place.as_deref(), Some("Settings › Models"));
        let policy = change(
            "settings · enrichment.claim_policy",
            "value.lease_ms",
            Some("1"),
            Some("2"),
        );
        assert_eq!(policy.name, "Enrichment claim policy · lease ms");
        assert_eq!(policy.place, None);
        let link = change(
            "settings · phone_link",
            "value.enabled",
            Some("false"),
            Some("true"),
        );
        assert_eq!(
            (
                link.name.as_str(),
                link.place.as_deref(),
                link.to.as_deref()
            ),
            (
                "Device link · enabled",
                Some("Settings › Pairing"),
                Some("On")
            )
        );
        let harness = change("harness profiles · claude", "argv", None, Some("[]"));
        assert_eq!(harness.name, "Harness profiles: claude · argv");
        assert_eq!(harness.place.as_deref(), Some("Settings › Harnesses"));
        let member = change(
            "prompt set types · default · code",
            "entry",
            None,
            Some("present"),
        );
        assert_eq!(member.name, "Prompt set types: default · code");
        for words in [&model, &policy, &link, &harness, &member] {
            assert!(
                !words.name.contains("value.") && !words.name.contains('_'),
                "{words:?}"
            );
        }
    }

    #[test]
    fn a_setting_named_once_reads_as_the_window_names_it() {
        assert_eq!(
            setting_words("settings · board.attachment_limits").0,
            "Largest attachment"
        );
        assert_eq!(
            setting_words("settings · board.sync"),
            ("Board updates".to_owned(), None)
        );
        assert_eq!(
            setting_words("settings · models.embed_content"),
            ("Content embedding model".to_owned(), Some(MODELS))
        );
        assert_eq!(
            setting_words("settings · models.probe_act_summaries").0,
            "Probe act summaries model"
        );
        assert_eq!(setting_words("settings · phone_link").0, "Device link");
        assert_eq!(
            setting_words("agent routes · summarize").0,
            "Agent routes: summarize"
        );
        assert_eq!(setting_words("probe keyless").0, "Probe keyless");
    }

    /// A setting no window row shows still reads in plain words, by the one
    /// table, and claims no place in Settings.
    #[test]
    fn board_updates_read_in_plain_words_never_their_stored_names() {
        let poll = change(
            "settings · board.sync",
            "value.mark_poll_ms",
            Some("1000"),
            Some("250"),
        );
        assert_eq!(
            poll,
            ChangeWords {
                name: "How often an open board checks for changes".to_owned(),
                tab: None,
                place: None,
                from: Some("1 second".to_owned()),
                to: Some("250 milliseconds".to_owned()),
            }
        );
        let page = change(
            "settings · board.sync",
            "value.archived_page_bytes",
            None,
            Some("262144"),
        );
        assert_eq!(
            (page.name.as_str(), page.to.as_deref()),
            ("Size of each page of archived cards", Some("256 KB"))
        );
        for words in [&poll, &page] {
            for stored in ["mark", "poll", "ms", "archived page bytes", "_"] {
                assert!(!words.name.contains(stored), "{words:?}");
            }
        }
    }

    /// A request for a channel shape reads in words on the card, the phone's
    /// question and a stale refusal alike, and claims no window row yet.
    #[test]
    fn a_channel_shape_change_reads_in_words_and_claims_no_place() {
        assert_eq!(
            setting_words("settings · board.channel_shape"),
            ("How board items reach sessions".to_owned(), None)
        );
        assert_eq!(
            setting_words("settings · board.channel_shape.orch"),
            ("How board items reach orch".to_owned(), None)
        );
        let form = change(
            "settings · board.channel_shape.orch",
            "value.timed.mode",
            None,
            Some("preview"),
        );
        assert_eq!(
            form,
            ChangeWords {
                name: "How board items reach orch · form for now".to_owned(),
                tab: None,
                place: None,
                from: None,
                to: Some("First line only".to_owned()),
            }
        );
        let until = change(
            "settings · board.channel_shape.orch",
            "value.timed.until",
            None,
            Some("2026-11-01T14:30:05+01:00"),
        );
        assert_eq!(until.to.as_deref(), Some("2026-11-01 13:30:05 UTC"));
        let base = change(
            "settings · board.channel_shape",
            "value.base.mode",
            Some("preview"),
            Some("full"),
        );
        assert_eq!(base.name, "How board items reach sessions · usual form");
        assert_eq!(base.from.as_deref(), Some("First line only"));
        assert_eq!(base.to.as_deref(), Some("Whole text"));
        for field in BOARD_CHANNEL_SHAPE_FIELDS {
            let words = change(
                "settings · board.channel_shape.orch",
                field.field,
                None,
                Some("5"),
            );
            assert!(
                !words.name.contains("value.") && !words.name.contains('_'),
                "{words:?}"
            );
            assert_eq!(words.place, None, "{words:?}");
        }
    }

    /// An end UTC cannot hold is shown as stored, never a panic, so the person
    /// can still read the request it came in.
    #[test]
    fn a_channel_shape_change_reads_in_words_and_a_far_end_stays_as_stored() {
        const FAR: &str = "9999-12-31T23:59:59-01:00";
        let until = change(
            "settings · board.channel_shape.orch",
            "value.timed.until",
            None,
            Some(FAR),
        );
        assert_eq!(until.to.as_deref(), Some(FAR));
    }

    #[test]
    fn work_queue_reads_in_words_without_a_settings_tab_or_place() {
        assert_eq!(
            setting_words("settings · board.queue"),
            ("Work queue".to_owned(), None)
        );
        for (field, name) in [
            ("value.states", "Work states and meanings"),
            ("value.eligible_columns", "Columns ready for work"),
            (
                "value.released_columns",
                "Columns that release waiting work",
            ),
            (
                "value.quiet_seconds",
                "Seconds before an owner counts as quiet",
            ),
            (
                "value.owed_check_seconds",
                "Seconds between a session's checks for owed work",
            ),
            ("value.triggers", "Events that hand out work"),
            ("value.writes_as", "Name used to hand over work"),
            ("value.holds_by", "Name that sets and lifts holds"),
        ] {
            assert_eq!(
                change("settings · board.queue", field, Some("old"), Some("new")),
                ChangeWords {
                    name: name.to_owned(),
                    tab: None,
                    place: None,
                    from: Some("old".to_owned()),
                    to: Some("new".to_owned()),
                }
            );
        }
    }

    #[test]
    fn sizes_and_days_read_as_the_settings_window_reads_them() {
        assert_eq!(bytes_words(7_340_032), "7 MB");
        assert_eq!(bytes_words(512 * 1024), "512 KB");
        assert_eq!(bytes_words(1_000), "1,000 bytes");
        assert_eq!(bytes_words(1_234_567), "1,234,567 bytes");
        assert_eq!(days_words(1), "1 day");
        assert_eq!(days_words(30), "30 days");
    }

    /// A second or more reads in seconds, a part of one with its decimals.
    #[test]
    fn times_of_a_second_or_more_read_in_seconds() {
        assert_eq!(millis_words(1), "1 millisecond");
        assert_eq!(millis_words(250), "250 milliseconds");
        assert_eq!(millis_words(999), "999 milliseconds");
        assert_eq!(millis_words(1000), "1 second");
        assert_eq!(millis_words(1500), "1.5 seconds");
        assert_eq!(millis_words(1250), "1.25 seconds");
        assert_eq!(millis_words(1001), "1.001 seconds");
        assert_eq!(millis_words(60_000), "60 seconds");
    }

    /// The app reads this table from the file [`app_json`] writes; the file
    /// must be what the table says now. `HYLLA_BLESS=1` rewrites it.
    #[test]
    fn the_apps_copy_of_the_table_is_the_table() {
        let path = std::path::Path::new(hylla_config::source_root::test_package_dir_str())
            .join("../../app/src/settings/settingLabels.json");
        let want = app_json();
        if std::env::var_os("HYLLA_BLESS").is_some() {
            std::fs::write(&path, &want).expect("write the app's table");
        }
        let have = std::fs::read_to_string(&path)
            .unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
        assert_eq!(
            have, want,
            "app/src/settings/settingLabels.json is not the table in labels.rs; run this test with HYLLA_BLESS=1"
        );
    }
}
