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
                value: ValueWords::Plain,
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

/// Stored tables whose rows the Settings window lists on one tab.
const TABLE_TABS: &[(&str, SettingsTab)] = &[
    ("harness_profiles", HARNESS),
    ("prompt_templates", PROMPTS),
    ("prompt_profiles", PROMPTS),
];

/// The `settings` keys a family of rows begins with, the words that name the
/// family, and its tab.
const KEY_FAMILIES: &[(&str, &str, SettingsTab)] = &[
    ("models.", "Model", MODELS),
    (crate::PHONE_LINK_KEY, "Device link", PAIRING),
];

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
    let id = id.strip_prefix("value").unwrap_or(id);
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

fn value_words(form: ValueWords, raw: &str) -> String {
    match form {
        ValueWords::Plain => raw.to_owned(),
        ValueWords::Bytes => raw.parse().map_or_else(|_| raw.to_owned(), bytes_words),
        ValueWords::Days => raw.parse().map_or_else(|_| raw.to_owned(), days_words),
        ValueWords::OnOff => match raw {
            "true" => "On".to_owned(),
            "false" => "Off".to_owned(),
            other => other.to_owned(),
        },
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
        for (start, words, tab) in KEY_FAMILIES {
            // `models.` names a family of keys; `phone_link` names one key.
            let rest = match start.strip_suffix('.') {
                Some(_) => key.strip_prefix(start),
                None => (key == *start).then_some(""),
            };
            if let Some(rest) = rest {
                let name = if rest.is_empty() {
                    (*words).to_owned()
                } else {
                    format!("{words} {rest}")
                };
                return (name, Some(*tab));
            }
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
    for (_, _, tab) in KEY_FAMILIES {
        tabs.insert(tab.id.to_owned(), tab.name.into());
    }
    for (_, tab) in TABLE_TABS {
        tabs.insert(tab.id.to_owned(), tab.name.into());
    }
    let mut out = serde_json::to_string_pretty(&serde_json::json!({
        "generated_by": "crates/hylla-settings/src/labels.rs; do not edit",
        "fields": fields,
        "tabs": tabs,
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
    }

    #[test]
    fn a_setting_with_no_window_row_reads_in_words_never_as_a_raw_path() {
        let model = change(
            "settings · models.summaries",
            "value.max_input_tokens",
            Some("8192"),
            Some("4096"),
        );
        assert_eq!(model.name, "Model summaries · max input tokens");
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
        assert_eq!(setting_words("settings · board.sync").0, "Board sync");
        assert_eq!(
            setting_words("settings · models.embed_content").0,
            "Model embed_content"
        );
        assert_eq!(
            setting_words("agent routes · summarize").0,
            "Agent routes: summarize"
        );
        assert_eq!(setting_words("probe keyless").0, "Probe keyless");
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

    /// The app reads this table from the file [`app_json`] writes; the file
    /// must be what the table says now. `HYLLA_BLESS=1` rewrites it.
    #[test]
    fn the_apps_copy_of_the_table_is_the_table() {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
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
