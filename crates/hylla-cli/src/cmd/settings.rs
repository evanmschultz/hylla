//! `hylla settings {set,get,list,reset,review,delete,forget}`: the operator door onto
//! `settings.db` rows, so no host needs a config file.
//!
//! Every write validates BEFORE it lands, through the resolver that later reads
//! the row, and a refusal writes nothing. Read verbs never create
//! `settings.db`: resolving what is declared must not mint state.
//!
//! The lagom ceilings (`lagom.policy.<name>`) and deny sets (`deny_set.<name>`)
//! a route names are whole documents: `set` replaces one, `reset` returns it to
//! its shipped definition, and a name with no row resolves to that definition.

use std::collections::BTreeSet;

use anyhow::{Context, bail};
use hylla_config::{
    AlgoModelSetting, CONCEPT_ANALOGY_POLICY_KEY, Cascade, Component, Provenance, ProviderSetting,
    ResolvedField,
};
use hylla_settings::{
    ATTACHMENT_LIMITS_KEY, AssetOrigin, AttachmentLimits, BOARD_ALIASES_KEY,
    BOARD_FRESH_OR_KEPT_KEY, BOARD_QUEUE_KEY, BOARD_RECIPIENTS_KEY, BOARD_SESSIONS_KEY,
    BOARD_SETTLED_KEY, BoardAliases, BoardFreshOrKept, BoardQueue, BoardRecipients, BoardSessions,
    BoardSettled, CorruptAsset, DENY_SET_PREFIX, LAGOM_POLICY_PREFIX, LSP_SESSION_BOUNDS_KEY,
    LSP_SESSION_POOL_KEY, LagomAsset, LspSessionBounds, LspSessionPoolPolicy, MODEL_SETTING_PREFIX,
    PHONE_LINK_KEY, PROVIDER_SETTING_PREFIX, PhoneLink, START_COMPONENT_KEY_PREFIX,
    START_PROFILE_KEY_PREFIX, SettingsDb, ShippedDifference, StartRowSet, VIEW_AND_TYPE,
    model_setting_key, provider_setting_key, settings_key_shown, shipped_attachment_limits,
    shipped_board_aliases, shipped_board_fresh_or_kept, shipped_board_queue,
    shipped_board_recipients, shipped_board_sessions, shipped_board_settled,
    shipped_lsp_session_bounds, shipped_lsp_session_pool,
};
use serde::Serialize;
use serde_json::Value as Json;

use crate::cmd::common;

mod import;

pub use import::{ImportOffender, ImportRefused, ImportedRow};

/// The `settings` subcommand tree.
#[derive(Debug, clap::Args)]
pub struct SettingsArgs {
    /// Which action to run.
    #[command(subcommand)]
    pub action: SettingsAction,
}

/// `hylla settings` actions.
#[derive(Debug, clap::Subcommand)]
pub enum SettingsAction {
    /// Stores a row. A component row (`hylla settings list` names each one:
    /// `weights`, `storage`, `storage.write`, `gdd`, `doc`, `search.vector`,
    /// `notify`, …), `lsp.session_bounds` and `lsp.session_pool` merge the
    /// given fields over the stored row; `board.attachment_limits`,
    /// `board.recipients`, `board.aliases`, `board.sessions`, `board.fresh_or_kept`,
    /// `board.settled`, `board.queue`,
    /// `phone_link`, `concepts.analogy_policy`, `models.<algo>`,
    /// `providers.<id>`, `lagom.policy.<name>` and `deny_set.<name>` replace
    /// it whole. `start_components/<name>` makes a start component or replaces
    /// its words whole, after every start profile that names it is checked
    /// with them. `start_profiles/<name>` makes a start profile or replaces it
    /// whole, after its line is checked. Each says "made", "no change" when the row equals
    /// the stored one, or "replaced" with each field that changed: its stored value, then
    /// its new value, or that the stored row did not read. `agent_types/<type>`
    /// accepts only `{"start_profile":"<profile>"}` and keeps the other type fields.
    /// In `board.queue`, `holds_by` is one board name or a list of name
    /// patterns (`["orch", "orch{n}"]`); a build from before lists cannot
    /// read a stored list, and a reset replaces the whole row, so to keep the
    /// other fields change only `holds_by` in the row `get` prints.
    Set {
        /// A component row, `board.attachment_limits`, `board.recipients`,
        /// `board.aliases`, `board.sessions`, `board.fresh_or_kept`, `board.settled`,
        /// `board.queue`, `lsp.session_bounds`,
        /// `lsp.session_pool`, `phone_link`, `concepts.analogy_policy`,
        /// `models.<algo>`, `providers.<id>`, `lagom.policy.<name>`,
        /// `deny_set.<name>`, `start_components/<name>`, `start_profiles/<name>`
        /// or `agent_types/<type>`.
        key: String,
        /// A JSON object. In a merge, `null` removes a field.
        #[arg(required_unless_present = "file")]
        value: Option<String>,
        /// Read the JSON object from this file instead, for a value too long
        /// to type; it is checked exactly as a typed one.
        #[arg(long, conflicts_with = "value")]
        file: Option<camino::Utf8PathBuf>,
        /// `concepts.analogy_policy` only, and required there: the row exactly
        /// as `hylla settings get concepts.analogy_policy` prints it (`null`
        /// when none is set). If the row has changed since, nothing is written.
        #[arg(long)]
        expected: Option<String>,
    },
    /// Shows each field's resolved value and where it came from;
    /// `concepts.analogy_policy` shows its whole row, as --expected takes it,
    /// `start_components/<name>` its stored words and `start_profiles/<name>`
    /// its stored before text and places, each as `set` takes them. For agent
    /// types, `get` and `set` take the type name, not its ID.
    Get {
        /// The row key.
        key: String,
    },
    /// Shows every component, model and provider row, every lagom policy
    /// and deny set by name, resolved, every start component and start profile
    /// of your own rows, and the key of each project that keeps start rows.
    List {
        /// Show only the start rows the project this folder is in keeps (its
        /// git repository, across every worktree), naming the project.
        #[arg(long)]
        project: bool,
    },
    /// Deletes a row, or one field of it. A lagom policy or deny set returns to
    /// its shipped definition, and so does a `<set>/<key>` row `review` lists.
    /// `agent_types/<type name>` restores only the shipped start profile. A type
    /// you created has no shipped profile to restore. `agent_types/<shipped ID>`
    /// restores the whole shipped type, not just its profile.
    Reset {
        /// The row key.
        key: String,
        /// One field to remove; omit to delete the whole row.
        field: Option<String>,
        /// `concepts.analogy_policy` only, and required there: the row exactly
        /// as `hylla settings get concepts.analogy_policy` prints it (`null`
        /// when none is set). If the row has changed since, nothing is removed.
        #[arg(long)]
        expected: Option<String>,
    },
    /// Lists every row Hylla ships a default for that holds something else:
    /// your edit, then the new default.
    Review,
    /// Deletes a start component or start profile you made:
    /// `start_components/<name>` or `start_profiles/<name>`. A profile an agent
    /// type starts with, a component a profile names, and a row Hylla ships are
    /// refused, and nothing is written; `reset` undoes your edits to a shipped
    /// row.
    Delete {
        /// `start_components/<name>` or `start_profiles/<name>`.
        key: String,
        /// Delete the row the project this folder is in keeps (its git
        /// repository, across every worktree), not your own row. Your own row of
        /// that name then stands for the project again.
        #[arg(long)]
        project: bool,
    },
    /// Removes every start row one project keeps: its start components, its
    /// start profiles and its choice of each agent type's start profile. Your
    /// own rows stand for it again. It asks nothing first, and it refuses a
    /// project that keeps none.
    #[command(group(
        clap::ArgGroup::new("which")
            .required(true)
            .args(["project", "project_key"])
    ))]
    Forget {
        /// The project this folder is in.
        #[arg(long)]
        project: bool,
        /// The project by its key, as `hylla settings list` names it, for a
        /// project whose folder is gone.
        #[arg(long, value_name = "KEY")]
        project_key: Option<String>,
    },
    /// Moves an old desktop-settings.toml into settings.db, once.
    // Spelled out, not taken from the doc comment: clap joins a paragraph
    // into one line, and every line of this help stays within 80 characters.
    #[command(
        about = "Moves an old desktop-settings.toml into settings.db, once",
        long_about = "\
Moves every value in an old desktop-settings.toml into settings.db, then
renames the file to desktop-settings.toml.imported.
Every value is checked first. If one fits no setting, nothing is written.",
        after_long_help = import::HELP
    )]
    ImportToml {
        /// The old desktop-settings.toml, in the data folder this changes.
        file: camino::Utf8PathBuf,
    },
}

/// One resolved field for `--json`.
#[derive(Debug, Serialize, PartialEq)]
pub struct FieldEntry {
    /// Dotted key.
    pub key: String,
    /// Resolved value; `null` when nothing declares it.
    pub value: Option<Json>,
    /// `shipped`, `settings:<row>` or `env:<VAR>`; `null` when nothing
    /// declares it.
    pub source: Option<String>,
}

/// One row, resolved.
#[derive(Debug, Serialize, PartialEq)]
pub struct RowEntry {
    /// Row key.
    pub key: String,
    /// Its fields.
    pub fields: Vec<FieldEntry>,
}

/// One top-level field a set of a start row changed.
#[derive(Debug, Serialize)]
pub struct FieldChange {
    /// The field's name.
    pub field: String,
    /// Its value in the row the set replaced; `null` when that row had no such field.
    pub old: Option<Json>,
    /// Its value in the stored row; `null` when the stored row has no such field.
    pub new: Option<Json>,
}

/// The report of a start row set: what it stored and, field by field, what it replaced.
fn start_row_report(key: String, set: StartRowSet) -> SettingsReport {
    let changes = set
        .previous
        .as_ref()
        .map_or_else(Vec::new, |previous| field_changes(previous, &set.stored));
    SettingsReport::SetStartRow {
        key,
        stored: set.stored,
        made: set.made,
        previous: set.previous,
        changes,
    }
}

/// Each top-level field whose value differs between `old` and `new`, in `old`'s field
/// order and then `new`'s. A row that is no JSON object counts as one field, `row`.
fn field_changes(old: &Json, new: &Json) -> Vec<FieldChange> {
    let (Json::Object(old_fields), Json::Object(new_fields)) = (old, new) else {
        return (old != new)
            .then(|| FieldChange {
                field: "row".to_owned(),
                old: Some(old.clone()),
                new: Some(new.clone()),
            })
            .into_iter()
            .collect();
    };
    let added = new_fields.keys().filter(|k| !old_fields.contains_key(*k));
    old_fields
        .keys()
        .chain(added)
        .filter_map(|field| {
            let (old, new) = (old_fields.get(field), new_fields.get(field));
            (old != new).then(|| FieldChange {
                field: field.clone(),
                old: old.cloned(),
                new: new.cloned(),
            })
        })
        .collect()
}

/// `hylla settings`'s typed result.
#[derive(Debug, Serialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum SettingsReport {
    /// `set`: the row as stored.
    Set {
        /// Row key.
        key: String,
        /// The stored row.
        stored: Json,
    },
    /// `set` of a start component or a start profile: the row as stored, whether the set
    /// made it, and what it replaced.
    #[serde(rename = "set")]
    SetStartRow {
        /// Row key.
        key: String,
        /// The stored row.
        stored: Json,
        /// Whether the set made the row; `false` when it replaced one of that name.
        made: bool,
        /// The row the set replaced, as it was stored; `null` when the set made the row, or
        /// when the row it replaced did not read.
        previous: Option<Json>,
        /// Each top-level field whose value differs between [`Self::SetStartRow::previous`]
        /// and the stored row. Empty when the set made the row, changed nothing, or replaced a
        /// row that did not read.
        changes: Vec<FieldChange>,
    },
    /// `get`.
    Get(RowEntry),
    /// `get` of a row written whole: the row exactly as `set` takes it, and as
    /// `--expected` takes it for a row written against the row its writer read.
    #[serde(rename = "get")]
    GetWhole {
        /// Row key.
        key: String,
        /// The stored row; `null` when none is set.
        row: Json,
        /// `settings:<row>`; `null` when none is set.
        source: Option<String>,
    },
    /// `list`.
    List {
        /// Every component, then every model and provider row.
        rows: Vec<RowEntry>,
    },
    /// `reset`.
    Reset {
        /// Row key.
        key: String,
        /// The field removed, or `null` for the whole row.
        field: Option<String>,
        /// Whether anything was there to remove.
        removed: bool,
    },
    /// `reset <set>/<key>`: the row now holds the shipped default.
    ResetToShipped {
        /// `<set>/<key>`.
        id: String,
    },
    /// `review`.
    Review {
        /// Every row that differs from its shipped default.
        rows: Vec<ShippedDifference>,
    },
    /// `list --project`: the start rows one project keeps.
    #[serde(rename = "list")]
    ListProject {
        /// The project's key: the real path of its repository's common git
        /// folder, else of its root folder.
        project: String,
        /// Every start component, then every start profile, the project keeps.
        rows: Vec<RowEntry>,
    },
    /// `delete`.
    Delete {
        /// Row key.
        key: String,
        /// The project whose row it was; `null` for your own rows.
        project: Option<String>,
        /// Whether anything was there to remove.
        removed: bool,
    },
    /// `forget`: how many start rows of each kind the project kept.
    Forget {
        /// The project's key.
        project: String,
        /// Start components removed.
        components: u64,
        /// Start profiles removed.
        profiles: u64,
        /// Choices of an agent type's start profile removed.
        type_profiles: u64,
        /// Every row removed.
        removed: u64,
    },
    /// `import-toml`: every value moved, and where the old file went.
    Imported {
        /// The old file, as given.
        file: String,
        /// Where the old file is now.
        renamed_to: String,
        /// One entry per row written, in row order.
        rows: Vec<import::ImportedRow>,
        /// Each `[remote_terminal]` key whose value `phone_link` already
        /// held, so nothing was written for it.
        already_in_phone_link: Vec<String>,
        /// Each `[remote_terminal]` key still holding the old shipped
        /// template's value, which nobody chose, so `phone_link` kept its own.
        old_default_not_carried: Vec<String>,
        /// The phone link file Hylla last wrote, deleted with its record now
        /// that nothing will read it.
        #[serde(skip_serializing_if = "Option::is_none")]
        removed_phone_link_file: Option<String>,
        /// A `.sha256` record with no phone link file beside it, deleted
        /// now that nothing will read it.
        #[serde(skip_serializing_if = "Option::is_none")]
        removed_record_of_no_file: Option<String>,
        /// A phone link file beside the old one that is not what Hylla last
        /// wrote, kept because it may hold a change made since.
        #[serde(skip_serializing_if = "Option::is_none")]
        kept_phone_link_file: Option<String>,
        /// Why [`Self::Imported::kept_phone_link_file`] was kept.
        #[serde(skip_serializing_if = "Option::is_none")]
        kept_phone_link_file_because: Option<import::KeptBecause>,
    },
    /// `set phone_link`: the row as stored, and what changed, one line per
    /// group of fields, so a success is short.
    #[serde(rename = "set")]
    SetPhoneLink {
        /// Row key.
        key: String,
        /// The stored row.
        stored: Json,
        /// One plain line per group that changed: on/off and address,
        /// commands, tuning. Empty when nothing changed.
        changed: Vec<String>,
    },
    /// `import-toml` on a file an earlier import already moved.
    AlreadyImported {
        /// The old file, as given.
        file: String,
        /// Where the earlier import left it.
        imported: String,
    },
}

impl SettingsReport {
    /// A short human rendering.
    pub fn human(&self) -> String {
        let row = |r: &RowEntry| {
            let mut out = r.key.clone();
            for f in &r.fields {
                let value = f
                    .value
                    .as_ref()
                    .map_or_else(|| "unset".to_owned(), Json::to_string);
                let source = f.source.as_deref().unwrap_or("-");
                out.push_str(&format!("\n  {} = {value}  ({source})", f.key));
            }
            out
        };
        match self {
            Self::Set { key, stored } => format!("saved {key}: {stored}"),
            Self::SetStartRow {
                key, stored, made, ..
            } if *made => format!("made {key}: {stored}"),
            Self::SetStartRow {
                key,
                stored,
                previous: None,
                ..
            } => format!("replaced {key}: {stored}\n  the stored row did not read"),
            Self::SetStartRow {
                key,
                stored,
                changes,
                ..
            } if changes.is_empty() => format!("no change to {key}: {stored}"),
            Self::SetStartRow {
                key,
                stored,
                changes,
                ..
            } => {
                let mut out = format!("replaced {key}: {stored}");
                for change in changes {
                    let old = change
                        .old
                        .as_ref()
                        .map_or_else(|| "unset".to_owned(), Json::to_string);
                    let new = change
                        .new
                        .as_ref()
                        .map_or_else(|| "unset".to_owned(), Json::to_string);
                    out.push_str(&format!("\n  {}: {old} -> {new}", change.field));
                }
                out
            }
            Self::SetPhoneLink { key, changed, .. } if changed.is_empty() => {
                format!("saved {key}: nothing changed")
            }
            Self::SetPhoneLink { key, changed, .. } => {
                let mut out = format!("saved {key}:");
                for line in changed {
                    out.push_str(&format!("\n  {line}"));
                }
                out
            }
            Self::Get(r) => row(r),
            // The row alone, on one line, so it pastes straight into
            // --expected, or into it through `$(…)`.
            Self::GetWhole { row, .. } => row.to_string(),
            Self::List { rows } => rows.iter().map(row).collect::<Vec<_>>().join("\n"),
            Self::Reset {
                key,
                field,
                removed,
            } => {
                let what = field
                    .as_ref()
                    .map_or_else(|| key.clone(), |f| format!("{key}.{f}"));
                if *removed {
                    format!("reset {what}")
                } else {
                    format!("{what} was not set")
                }
            }
            Self::ResetToShipped { id } => format!("{id} now holds the shipped default"),
            Self::ListProject { project, rows } if rows.is_empty() => {
                format!("the project {project} keeps no start rows")
            }
            Self::ListProject { project, rows } => format!(
                "start rows of the project {project}:\n{}",
                rows.iter().map(row).collect::<Vec<_>>().join("\n")
            ),
            Self::Delete {
                key,
                project,
                removed,
            } => {
                let of = project.as_ref().map_or_else(
                    || "your own rows".to_owned(),
                    |project| format!("the project {project}"),
                );
                if *removed {
                    format!("deleted {key} of {of}")
                } else {
                    format!("{key} was not set in {of}; nothing was removed")
                }
            }
            Self::Forget {
                project,
                components,
                profiles,
                type_profiles,
                removed,
            } => format!(
                "forgot the project {project}: removed {removed} start row(s): \
                 {components} component(s), {profiles} profile(s), \
                 {type_profiles} agent type choice(s)"
            ),
            Self::Review { rows } if rows.is_empty() => {
                "every setting matches the shipped defaults".to_owned()
            }
            Self::Review { rows } => {
                let mut out = format!("{} setting(s) differ from the new defaults.", rows.len());
                for d in rows {
                    out.push_str(&format!("\n\n{}", d.id));
                    for (field, yours, shipped) in changed_fields(&d.yours, &d.shipped) {
                        out.push_str(&format!(
                            "\n  {field}\n    yours:       {yours}\n    new default: {shipped}"
                        ));
                    }
                    out.push_str(&format!(
                        "\n  take the default: hylla settings reset {}",
                        d.id
                    ));
                }
                out
            }
            Self::Imported {
                file,
                renamed_to,
                rows,
                already_in_phone_link,
                old_default_not_carried,
                removed_phone_link_file,
                removed_record_of_no_file,
                kept_phone_link_file,
                kept_phone_link_file_because,
            } => {
                let nothing = "Nothing was written to settings.db.";
                let mut out = format!("Imported this file:\n  {file}\n");
                out.push_str(&match (
                    rows.is_empty(),
                    already_in_phone_link.is_empty(),
                    old_default_not_carried.is_empty(),
                ) {
                    (false, ..) => "Moved into settings.db:".to_owned(),
                    (true, true, true) => format!("It holds no settings.\n{nothing}"),
                    (true, false, true) => {
                        format!("Every phone link value in it is already in Hylla.\n{nothing}")
                    }
                    (true, true, false) => {
                        format!("Every phone link value in it was an old default.\n{nothing}")
                    }
                    (true, false, false) => format!(
                        "Every phone link value in it is already in Hylla or was an old \
                         default.\n{nothing}"
                    ),
                });
                for row in rows {
                    for key in &row.keys {
                        out.push_str(&format!("\n  {key} -> {}", row.row));
                    }
                }
                for (keys, head) in [
                    (
                        already_in_phone_link,
                        format!("Already in {PHONE_LINK_KEY}, so nothing was written for them:"),
                    ),
                    (
                        old_default_not_carried,
                        format!(
                            "Old default, not carried over ({PHONE_LINK_KEY} keeps its own value):"
                        ),
                    ),
                ] {
                    if !keys.is_empty() {
                        out.push_str(&format!("\n\n{head}"));
                        for key in keys {
                            out.push_str(&format!("\n  {key}"));
                        }
                    }
                }
                out.push_str(&format!("\n\nThe old file is now:\n  {renamed_to}"));
                if let Some(removed) = removed_phone_link_file {
                    out.push_str(&format!(
                        "\nDeleted the phone link file Hylla wrote, and its record:\n  {removed}"
                    ));
                }
                if let Some(record) = removed_record_of_no_file {
                    // By name only: it sits beside the old file named above.
                    let name = camino::Utf8Path::new(record)
                        .file_name()
                        .unwrap_or(record.as_str());
                    out.push_str(&format!("\nDeleted {name}: its file is gone."));
                }
                if let Some(kept) = kept_phone_link_file {
                    let why = kept_phone_link_file_because
                        .map_or("It is not what Hylla last wrote.", |why| why.sentence());
                    out.push_str(&format!(
                        "\nKept this phone link file. {why}\
                         \nNothing reads it now:\n  {kept}"
                    ));
                }
                out
            }
            Self::AlreadyImported { file, imported } => format!(
                "This file was already imported. Nothing to do:\n  {file}\
                 \nThe old file is now:\n  {imported}"
            ),
        }
    }
}

/// The top-level fields that differ, each with both values; `--json` carries the whole rows.
/// A value that is not an object is compared whole under `value`.
fn changed_fields(yours: &Json, shipped: &Json) -> Vec<(String, String, String)> {
    let show = |v: Option<&Json>| v.map_or_else(|| "not set".to_owned(), Json::to_string);
    let (Json::Object(a), Json::Object(b)) = (yours, shipped) else {
        return vec![("value".to_owned(), show(Some(yours)), show(Some(shipped)))];
    };
    a.keys()
        .chain(b.keys())
        .collect::<BTreeSet<_>>()
        .into_iter()
        .filter(|k| a.get(*k) != b.get(*k))
        .map(|k| (k.clone(), show(a.get(k)), show(b.get(k))))
        .collect()
}

/// Which kind of cascade-backed row a key names.
enum RowKey<'a> {
    Component(&'static Component),
    Model(&'a str),
    Provider(&'a str),
}

/// The lagom document a key names, if it names one. Checked before [`classify`]: these rows
/// are whole documents resolved by name, not cascade fields.
fn lagom_key(key: &str) -> Option<(LagomAsset, &str)> {
    if let Some(name) = key.strip_prefix(LAGOM_POLICY_PREFIX) {
        return Some((LagomAsset::Policy, name));
    }
    key.strip_prefix(DENY_SET_PREFIX)
        .map(|name| (LagomAsset::DenySet, name))
}

fn classify(key: &str) -> anyhow::Result<RowKey<'_>> {
    if let Some(component) = hylla_config::component(key) {
        return Ok(RowKey::Component(component));
    }
    if let Some(algo) = key.strip_prefix(MODEL_SETTING_PREFIX) {
        return Ok(RowKey::Model(algo));
    }
    if let Some(provider) = key.strip_prefix(PROVIDER_SETTING_PREFIX) {
        return Ok(RowKey::Provider(provider));
    }
    if [
        ATTACHMENT_LIMITS_KEY,
        BOARD_RECIPIENTS_KEY,
        BOARD_ALIASES_KEY,
        BOARD_SESSIONS_KEY,
        BOARD_FRESH_OR_KEPT_KEY,
        BOARD_SETTLED_KEY,
        LSP_SESSION_BOUNDS_KEY,
        LSP_SESSION_POOL_KEY,
        PHONE_LINK_KEY,
        CONCEPT_ANALOGY_POLICY_KEY,
    ]
    .contains(&key)
        || lagom_key(key).is_some()
    {
        bail!("`{key}` is a settings row, but this settings operation does not support it");
    }
    let components: Vec<&str> = hylla_config::COMPONENTS.iter().map(|c| c.key).collect();
    bail!(
        "`{}` is not a settings row; use one of {}, {ATTACHMENT_LIMITS_KEY}, \
         {BOARD_RECIPIENTS_KEY}, {BOARD_ALIASES_KEY}, {BOARD_SESSIONS_KEY}, \
         {BOARD_FRESH_OR_KEPT_KEY}, {BOARD_SETTLED_KEY}, {BOARD_QUEUE_KEY}, \
         {LSP_SESSION_BOUNDS_KEY}, {LSP_SESSION_POOL_KEY}, {PHONE_LINK_KEY}, \
         {CONCEPT_ANALOGY_POLICY_KEY}, models.<algo>, providers.<id>, \
         lagom.policy.<name>, deny_set.<name>, start_components/<name>, \
         start_profiles/<name> or agent_types/<type>",
        settings_key_shown(key),
        components.join(", ")
    )
}

/// A value refused for the row `key`, typed so `--json` names the row and why.
fn invalid(key: &str, detail: impl std::fmt::Display) -> anyhow::Error {
    hylla_config::ConfigError::InvalidSettingsRow {
        key: key.to_owned(),
        detail: detail.to_string(),
    }
    .into()
}

/// A language-server session row: one typed document every ingest reads, whose
/// fields are set by name and are all required.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SessionRow {
    /// [`LSP_SESSION_BOUNDS_KEY`].
    Bounds,
    /// [`LSP_SESSION_POOL_KEY`].
    Pool,
}

impl SessionRow {
    fn of(key: &str) -> Option<Self> {
        match key {
            LSP_SESSION_BOUNDS_KEY => Some(Self::Bounds),
            LSP_SESSION_POOL_KEY => Some(Self::Pool),
            _ => None,
        }
    }

    fn key(self) -> &'static str {
        match self {
            Self::Bounds => LSP_SESSION_BOUNDS_KEY,
            Self::Pool => LSP_SESSION_POOL_KEY,
        }
    }

    /// The row Hylla ships, as stored.
    fn shipped(self) -> anyhow::Result<serde_json::Map<String, Json>> {
        let shipped = match self {
            Self::Bounds => serde_json::to_value(shipped_lsp_session_bounds()?)?,
            Self::Pool => serde_json::to_value(shipped_lsp_session_pool()?)?,
        };
        match shipped {
            Json::Object(fields) => Ok(fields),
            other => bail!("the shipped `{}` row is not an object: {other}", self.key()),
        }
    }

    /// Stores `row` once the reader every ingest uses accepts it: an unknown
    /// field, a missing one, a value of the wrong kind or a zero the reader
    /// refuses writes nothing. Returns the row as stored.
    async fn store(self, db: &SettingsDb, row: Json) -> anyhow::Result<Json> {
        let key = self.key();
        let fields = self
            .shipped()?
            .keys()
            .cloned()
            .collect::<Vec<_>>()
            .join(", ");
        let refused = |e: serde_json::Error| {
            invalid(
                key,
                format!("{e}; `{key}` holds exactly these fields, each declared: {fields}"),
            )
        };
        match self {
            Self::Bounds => {
                let typed: LspSessionBounds = serde_json::from_value(row).map_err(refused)?;
                db.lsp_session_bounds_set(&typed).await?;
            }
            Self::Pool => {
                let typed: LspSessionPoolPolicy = serde_json::from_value(row).map_err(refused)?;
                db.lsp_session_pool_set(&typed).await?;
            }
        }
        stored_row(db, key)
            .await?
            .with_context(|| format!("`{key}` is absent after it was saved"))
    }

    /// Merges `patch`'s fields over the stored row and stores the result.
    async fn set(self, db: &SettingsDb, patch: &Json) -> anyhow::Result<Json> {
        let key = self.key();
        let stored = stored_row(db, key).await?;
        let row = hylla_config::merge_row(key, stored.as_ref(), patch)?;
        self.store(db, row).await
    }

    /// Returns the whole row, or one field of it, to what Hylla ships.
    async fn reset(self, db: &SettingsDb, field: Option<&str>) -> anyhow::Result<()> {
        let key = self.key();
        let shipped = self.shipped()?;
        let Some(field) = field else {
            self.store(db, Json::Object(shipped)).await?;
            return Ok(());
        };
        let Some(value) = shipped.get(field) else {
            return Err(invalid(
                key,
                format!(
                    "`{field}` is not a field of `{key}`; its fields are {}",
                    shipped.keys().cloned().collect::<Vec<_>>().join(", ")
                ),
            ));
        };
        let patch = Json::Object([(field.to_owned(), value.clone())].into_iter().collect());
        self.set(db, &patch).await?;
        Ok(())
    }

    /// Every field as stored, then any the row holds that it should not. A
    /// root with no `settings.db` yet reads the shipped row, which its first
    /// open seeds.
    async fn get(self, env: &common::HostEnv) -> anyhow::Result<RowEntry> {
        let key = self.key();
        let shipped = self.shipped()?;
        let db = common::settings_for_read(env).await?;
        let (row, source) = match stored_row(&db, key).await? {
            Some(Json::Object(row)) => (Some(row), format!("settings:{key}")),
            Some(other) => bail!("the stored `{key}` row is not an object: {other}"),
            None if !common::settings_db_exists(env)? => {
                (Some(shipped.clone()), "shipped".to_owned())
            }
            None => (None, String::new()),
        };
        let mut names: Vec<&String> = shipped.keys().collect();
        if let Some(row) = &row {
            names.extend(row.keys().filter(|name| !shipped.contains_key(*name)));
        }
        let fields = names
            .into_iter()
            .map(|name| {
                let value = row.as_ref().and_then(|row| row.get(name)).cloned();
                FieldEntry {
                    key: format!("{key}.{name}"),
                    source: value.as_ref().map(|_| source.clone()),
                    value,
                }
            })
            .collect();
        Ok(RowEntry {
            key: key.to_owned(),
            fields,
        })
    }
}

/// Runs a `settings` action.
pub async fn run(env: &common::HostEnv, args: SettingsArgs) -> anyhow::Result<SettingsReport> {
    match args.action {
        SettingsAction::Set {
            key,
            value,
            file,
            expected,
        } => {
            let value = match (value, file) {
                (Some(value), None) => value,
                (None, Some(file)) => std::fs::read_to_string(&file).with_context(|| {
                    let shown = settings_key_shown(&key);
                    format!("read {file} for `{shown}`; nothing was written")
                })?,
                _ => bail!(
                    "give `{}` a JSON value or --file, one of them; nothing was written",
                    settings_key_shown(&key)
                ),
            };
            let expected = analogy_expected(&key, expected, "written")?;
            if let Some(name) = key.strip_prefix("agent_types/") {
                let db = common::open_settings_db(env).await?;
                hylla_runtime::settings_ready(&db).await?;
                let stored = db.agent_type_settings_set(name, &value).await?;
                return Ok(SettingsReport::Set { key, stored });
            }
            if let Some(row) = SessionRow::of(&key) {
                let patch: Json = serde_json::from_str(&value)
                    .map_err(|e| invalid(&key, format!("the value is not JSON: {e}")))
                    .with_context(|| format!("refused `{key}`; nothing was written"))?;
                let db = common::open_settings_db(env).await?;
                let stored = row
                    .set(&db, &patch)
                    .await
                    .with_context(|| format!("refused `{key}`; nothing was written"))?;
                return Ok(SettingsReport::Set { key, stored });
            }
            if key == ATTACHMENT_LIMITS_KEY {
                let db = common::open_settings_db(env).await?;
                let stored = set_attachment_limits(&db, &value)
                    .await
                    .with_context(|| format!("refused `{key}`; nothing was written"))?;
                return Ok(SettingsReport::Set { key, stored });
            }
            if key == BOARD_RECIPIENTS_KEY {
                let db = common::open_settings_db(env).await?;
                let stored = set_board_recipients(&db, &value)
                    .await
                    .with_context(|| format!("refused `{key}`; nothing was written"))?;
                return Ok(SettingsReport::Set { key, stored });
            }
            if key == BOARD_ALIASES_KEY {
                let db = common::open_settings_db(env).await?;
                let sessions = common::root_dirs(env)?.board_sessions();
                let stored = set_board_aliases(&db, sessions.path.as_std_path(), &value)
                    .await
                    .with_context(|| format!("refused `{key}`; nothing was written"))?;
                return Ok(SettingsReport::Set { key, stored });
            }
            if key == PHONE_LINK_KEY {
                let db = common::open_settings_db(env).await?;
                let (stored, changed) = set_phone_link(&db, &value)
                    .await
                    .with_context(|| format!("refused `{key}`; nothing was written"))?;
                return Ok(SettingsReport::SetPhoneLink {
                    key,
                    stored,
                    changed,
                });
            }
            if key == BOARD_QUEUE_KEY {
                let db = common::open_settings_db(env).await?;
                let stored = set_board_queue(&db, &value)
                    .await
                    .with_context(|| format!("refused `{key}`; nothing was written"))?;
                return Ok(SettingsReport::Set { key, stored });
            }
            if key == BOARD_SESSIONS_KEY {
                let db = common::open_settings_db(env).await?;
                let stored = set_board_sessions(&db, &value)
                    .await
                    .with_context(|| format!("refused `{key}`; nothing was written"))?;
                return Ok(SettingsReport::Set { key, stored });
            }
            if key == BOARD_FRESH_OR_KEPT_KEY {
                let db = common::open_settings_db(env).await?;
                let stored = set_board_fresh_or_kept(&db, &value)
                    .await
                    .with_context(|| format!("refused `{key}`; nothing was written"))?;
                return Ok(SettingsReport::Set { key, stored });
            }
            if key == BOARD_SETTLED_KEY {
                let db = common::open_settings_db(env).await?;
                let stored = set_board_settled(&db, &value)
                    .await
                    .with_context(|| format!("refused `{key}`; nothing was written"))?;
                return Ok(SettingsReport::Set { key, stored });
            }
            if let Some(name) = key.strip_prefix(START_COMPONENT_KEY_PREFIX) {
                let db = common::open_settings_db(env).await?;
                let set = db
                    .start_component_set_declaration(name, &value)
                    .await
                    .with_context(|| {
                        let shown = settings_key_shown(&key);
                        format!("refused `{shown}`; nothing was written")
                    })?;
                return Ok(start_row_report(key, set));
            }
            if let Some(name) = key.strip_prefix(START_PROFILE_KEY_PREFIX) {
                let db = common::open_settings_db(env).await?;
                let set = db
                    .start_profile_set_declaration(name, &value)
                    .await
                    .with_context(|| {
                        let shown = settings_key_shown(&key);
                        format!("refused `{shown}`; nothing was written")
                    })?;
                return Ok(start_row_report(key, set));
            }
            if let Some(expected) = expected {
                let row: Json = serde_json::from_str(&value)
                    .map_err(|e| invalid(&key, format!("the value is not JSON: {e}")))
                    .with_context(|| format!("refused `{key}`; nothing was written"))?;
                let db = common::open_settings_db(env).await?;
                let stored = db
                    .concept_analogy_policy_set(row, expected)
                    .await
                    .map_err(|e| analogy_refusal(e, &key, "written"))?;
                return Ok(SettingsReport::Set {
                    key,
                    stored: serde_json::to_value(stored)?,
                });
            }
            if let Some((kind, name)) = lagom_key(&key) {
                // The raw text goes to the document reader, never through a generic JSON
                // parse first, so what is checked is exactly what the user wrote.
                let db = common::open_settings_db(env).await?;
                let stored = set_asset(&db, kind, name, &value)
                    .await
                    .with_context(|| format!("refused `{key}`; nothing was written"))?;
                return Ok(SettingsReport::Set { key, stored });
            }
            let patch: Json = serde_json::from_str(&value).with_context(|| {
                format!("`{}`: the value is not JSON", settings_key_shown(&key))
            })?;
            let db = common::open_settings_db(env).await?;
            let stored = set(&db, &key, &patch).await.with_context(|| {
                let shown = settings_key_shown(&key);
                format!("refused `{shown}`; nothing was written")
            })?;
            Ok(SettingsReport::Set { key, stored })
        }
        SettingsAction::Get { key } => {
            if let Some(name) = key.strip_prefix("agent_types/") {
                let fresh = !common::settings_db_exists(env)?;
                let db = common::settings_for_read(env).await?;
                let source = if fresh {
                    "shipped".to_owned()
                } else {
                    hylla_runtime::settings_ready(&db).await?;
                    format!("settings:{key}")
                };
                let fields = db
                    .agent_type_settings_fields(name, fresh)
                    .await?
                    .into_iter()
                    .map(|(field, value)| FieldEntry {
                        key: format!("{key}.{field}"),
                        value: Some(value),
                        source: Some(source.clone()),
                    })
                    .collect();
                return Ok(SettingsReport::Get(RowEntry { key, fields }));
            }
            if let Some(row) = SessionRow::of(&key) {
                return Ok(SettingsReport::Get(row.get(env).await?));
            }
            if key == ATTACHMENT_LIMITS_KEY {
                return Ok(SettingsReport::Get(get_attachment_limits(env).await?));
            }
            if key == BOARD_RECIPIENTS_KEY {
                return Ok(SettingsReport::Get(get_board_recipients(env).await?));
            }
            if key == BOARD_ALIASES_KEY {
                return Ok(SettingsReport::Get(get_board_aliases(env).await?));
            }
            if key == BOARD_QUEUE_KEY {
                return Ok(SettingsReport::Get(get_board_queue(env).await?));
            }
            if key == BOARD_SESSIONS_KEY {
                return Ok(SettingsReport::Get(get_board_sessions(env).await?));
            }
            if key == BOARD_FRESH_OR_KEPT_KEY {
                return Ok(SettingsReport::Get(get_board_fresh_or_kept(env).await?));
            }
            if key == BOARD_SETTLED_KEY {
                return Ok(SettingsReport::Get(get_board_settled(env).await?));
            }
            if key == PHONE_LINK_KEY {
                return Ok(SettingsReport::Get(get_phone_link(env).await?));
            }
            if key == CONCEPT_ANALOGY_POLICY_KEY {
                return get_concept_analogy_policy_row(env).await;
            }
            if let Some(name) = key.strip_prefix(START_COMPONENT_KEY_PREFIX) {
                let db = common::settings_for_read(env).await?;
                let row = db
                    .start_component_declaration(name)
                    .await
                    .with_context(|| format!("read `{}`", settings_key_shown(&key)))?;
                let source = Some(format!("settings:{key}"));
                return Ok(SettingsReport::GetWhole { key, row, source });
            }
            if let Some(name) = key.strip_prefix(START_PROFILE_KEY_PREFIX) {
                let db = common::settings_for_read(env).await?;
                let row = db
                    .start_profile_declaration(name)
                    .await
                    .with_context(|| format!("read `{}`", settings_key_shown(&key)))?;
                let source = Some(format!("settings:{key}"));
                return Ok(SettingsReport::GetWhole { key, row, source });
            }
            if let Some((kind, name)) = lagom_key(&key) {
                let db = common::settings_for_read(env).await?;
                return Ok(SettingsReport::Get(get_asset(&db, kind, name).await?));
            }
            let cascade = common::build_cascade_with_settings(env).await?;
            Ok(SettingsReport::Get(get(&cascade, &key)?))
        }
        SettingsAction::List { project: true } => {
            let project = folder_project()?;
            let db = common::settings_for_read(env).await?;
            let rows = start_rows(&db, Some(&project)).await?;
            Ok(SettingsReport::ListProject { project, rows })
        }
        SettingsAction::List { project: false } => {
            let cascade = common::build_cascade_with_settings(env).await?;
            let mut rows = list(&cascade)?;
            rows.push(get_attachment_limits(env).await?);
            rows.push(get_board_recipients(env).await?);
            rows.push(get_board_aliases(env).await?);
            rows.push(get_board_sessions(env).await?);
            rows.push(get_board_fresh_or_kept(env).await?);
            rows.push(get_board_settled(env).await?);
            rows.push(get_board_queue(env).await?);
            rows.push(get_concept_analogy_policy(env).await?);
            for row in [SessionRow::Bounds, SessionRow::Pool] {
                rows.push(row.get(env).await?);
            }
            let db = common::settings_for_read(env).await?;
            rows.extend(list_assets(&db).await?);
            rows.extend(start_rows(&db, None).await?);
            rows.push(start_row_projects(&db).await?);
            Ok(SettingsReport::List { rows })
        }
        SettingsAction::Delete { key, project } => {
            let shown = settings_key_shown(&key).to_owned();
            let (component, name) = match (
                key.strip_prefix(START_COMPONENT_KEY_PREFIX),
                key.strip_prefix(START_PROFILE_KEY_PREFIX),
            ) {
                (Some(name), _) => (true, name),
                (None, Some(name)) => (false, name),
                (None, None) => bail!(
                    "`{shown}` is no start row; delete takes start_components/<name> or \
                     start_profiles/<name>, and `hylla settings reset` takes every other row; \
                     nothing was removed"
                ),
            };
            let project = if project {
                Some(folder_project()?)
            } else {
                None
            };
            let db = common::open_settings_db(env).await?;
            let removed = if component {
                db.start_component_remove(project.as_deref(), name).await
            } else {
                db.start_profile_remove(project.as_deref(), name).await
            }
            .with_context(|| format!("refused to delete `{shown}`; nothing was written"))?;
            Ok(SettingsReport::Delete {
                key: shown,
                project,
                removed,
            })
        }
        SettingsAction::Forget {
            project: _,
            project_key,
        } => {
            // The argument group lets exactly one of --project and --project-key through.
            let project = match project_key {
                Some(key) => key,
                None => folder_project()?,
            };
            let db = common::open_settings_db(env).await?;
            let forgotten = db
                .project_start_rows_forget_kept(&project)
                .await
                .context("refused to forget the project's start rows; nothing was written")?;
            Ok(SettingsReport::Forget {
                project,
                components: forgotten.components,
                profiles: forgotten.profiles,
                type_profiles: forgotten.type_profiles,
                removed: forgotten.rows(),
            })
        }
        SettingsAction::ImportToml { file } => import::run(env, &file).await,
        SettingsAction::Review => {
            let db = common::settings_for_read(env).await?;
            let rows = hylla_workflow::shipped_differences(&db)
                .await
                .context("compare settings.db with the shipped defaults")?;
            Ok(SettingsReport::Review { rows })
        }
        SettingsAction::Reset {
            key,
            field,
            expected,
        } => {
            let expected = analogy_expected(&key, expected, "removed")?;
            // No cascade row, lagom document or model/provider key holds a `/`; every seeded
            // row's id does.
            if key.contains('/') {
                if let Some(field) = field {
                    bail!("`{key}` is reset whole; reset takes no field, not `{field}`");
                }
                let db = common::open_settings_db(env).await?;
                if let Some(name) = key.strip_prefix("agent_types/") {
                    hylla_runtime::settings_ready(&db).await?;
                    db.agent_type_settings_reset(name).await.with_context(|| {
                        format!("refused to reset `{key}`; nothing was written")
                    })?;
                    tracing::info!(row = %key, "reset to the shipped default");
                    return Ok(SettingsReport::ResetToShipped { id: key });
                }
                hylla_workflow::reset_to_shipped(&db, &key)
                    .await
                    .map_err(|e| match e {
                        hylla_workflow::ResetError::Settings(e) => common::reset_refusal(e, &key),
                        e => anyhow::Error::new(e)
                            .context(format!("refused to reset `{key}`; nothing was written")),
                    })?;
                return Ok(SettingsReport::ResetToShipped { id: key });
            }
            if let Some(row) = SessionRow::of(&key) {
                let db = common::open_settings_db(env).await?;
                // Back to the shipped row, never to no row: with none declared,
                // every ingest that needs a language server refuses.
                row.reset(&db, field.as_deref())
                    .await
                    .with_context(|| format!("refused to reset `{key}`; nothing was written"))?;
                let id = field.map_or(key, |field| format!("{}.{field}", row.key()));
                return Ok(SettingsReport::ResetToShipped { id });
            }
            if key == ATTACHMENT_LIMITS_KEY {
                if let Some(field) = field {
                    bail!("`{key}` is replaced whole; reset takes no field, not `{field}`");
                }
                let db = common::open_settings_db(env).await?;
                // Back to the shipped limit, never to no row: with no limit
                // declared, every attach is refused.
                db.attachment_limits_set(&shipped_attachment_limits()?)
                    .await
                    .with_context(|| format!("refused to reset `{key}`; nothing was written"))?;
                return Ok(SettingsReport::ResetToShipped { id: key });
            }
            if key == BOARD_RECIPIENTS_KEY {
                if let Some(field) = field {
                    bail!("`{key}` is replaced whole; reset takes no field, not `{field}`");
                }
                let db = common::open_settings_db(env).await?;
                // Back to the shipped list, never to no row: with none declared,
                // nothing the person writes starts addressed to anyone.
                db.board_recipients_set(&shipped_board_recipients()?)
                    .await
                    .with_context(|| format!("refused to reset `{key}`; nothing was written"))?;
                return Ok(SettingsReport::ResetToShipped { id: key });
            }
            if key == BOARD_ALIASES_KEY {
                if let Some(field) = field {
                    bail!("`{key}` is replaced whole; reset takes no field, not `{field}`");
                }
                let db = common::open_settings_db(env).await?;
                let sessions = common::root_dirs(env)?.board_sessions();
                db.board_aliases_set(sessions.path.as_std_path(), &shipped_board_aliases()?)
                    .await
                    .with_context(|| format!("refused to reset `{key}`; nothing was written"))?;
                return Ok(SettingsReport::ResetToShipped { id: key });
            }
            if key == BOARD_QUEUE_KEY {
                if let Some(field) = field {
                    bail!("`{key}` is replaced whole; reset takes no field, not `{field}`");
                }
                let db = common::open_settings_db(env).await?;
                let value = serde_json::to_string(&shipped_board_queue()?)?;
                set_board_queue(&db, &value)
                    .await
                    .with_context(|| format!("refused to reset `{key}`; nothing was written"))?;
                return Ok(SettingsReport::ResetToShipped { id: key });
            }
            if key == BOARD_SESSIONS_KEY {
                if let Some(field) = field {
                    bail!("`{key}` is replaced whole; reset takes no field, not `{field}`");
                }
                let db = common::open_settings_db(env).await?;
                db.board_sessions_set(&shipped_board_sessions()?)
                    .await
                    .with_context(|| format!("refused to reset `{key}`; nothing was written"))?;
                return Ok(SettingsReport::ResetToShipped { id: key });
            }
            if key == BOARD_FRESH_OR_KEPT_KEY {
                if let Some(field) = field {
                    bail!("`{key}` is replaced whole; reset takes no field, not `{field}`");
                }
                let db = common::open_settings_db(env).await?;
                // Back to the shipped switch, never to no row: with none declared,
                // Hylla refuses to tell fresh from kept.
                db.board_fresh_or_kept_set(&shipped_board_fresh_or_kept()?)
                    .await
                    .with_context(|| format!("refused to reset `{key}`; nothing was written"))?;
                return Ok(SettingsReport::ResetToShipped { id: key });
            }
            if key == BOARD_SETTLED_KEY {
                if let Some(field) = field {
                    bail!("`{key}` is replaced whole; reset takes no field, not `{field}`");
                }
                let db = common::open_settings_db(env).await?;
                // Back to the shipped columns, never to no row: with none declared, an edit
                // that leaves out a card link is refused.
                db.board_settled_set(&shipped_board_settled()?)
                    .await
                    .with_context(|| format!("refused to reset `{key}`; nothing was written"))?;
                return Ok(SettingsReport::ResetToShipped { id: key });
            }
            if let Some(expected) = expected {
                if let Some(field) = field {
                    bail!(
                        "Nothing was removed: `{key}` is reset whole, so reset takes no \
                         field, not `{field}`."
                    );
                }
                // Hylla ships no thresholds, so a reset removes the row and
                // every reader that needs one refuses until it is set again.
                let db = common::open_settings_db(env).await?;
                let removed = db
                    .concept_analogy_policy_clear(expected)
                    .await
                    .map_err(|e| analogy_refusal(e, &key, "removed"))?;
                return Ok(SettingsReport::Reset {
                    key,
                    field: None,
                    removed,
                });
            }
            if let Some((kind, name)) = lagom_key(&key) {
                if let Some(field) = field {
                    bail!("`{key}` is replaced whole; reset takes no field, not `{field}`");
                }
                let db = common::open_settings_db(env).await?;
                let removed = match kind {
                    LagomAsset::Policy => db.lagom_policy_reset(name).await,
                    LagomAsset::DenySet => db.deny_set_reset(name).await,
                }
                .with_context(|| format!("refused to reset `{key}`; nothing was written"))?;
                return Ok(SettingsReport::Reset {
                    key,
                    field: None,
                    removed,
                });
            }
            if key == PHONE_LINK_KEY {
                if let Some(field) = field {
                    bail!("`{key}` is reset whole; reset takes no field, not `{field}`");
                }
                let db = common::open_settings_db(env).await?;
                let removed = db
                    .setting_delete(PHONE_LINK_KEY)
                    .await
                    .with_context(|| format!("refused to reset `{key}`; nothing was written"))?;
                return Ok(SettingsReport::Reset {
                    key,
                    field: None,
                    removed,
                });
            }
            let db = common::open_settings_db(env).await?;
            let removed = reset(&db, &key, field.as_deref())
                .await
                .with_context(|| format!("refused to reset `{key}`; nothing was written"))?;
            Ok(SettingsReport::Reset {
                key,
                field,
                removed,
            })
        }
    }
}

/// The key of the project this folder is in, as a launch started here finds it.
fn folder_project() -> anyhow::Result<String> {
    let here = std::env::current_dir().context("read this folder")?;
    let here = here
        .to_str()
        .context("this folder's path is not UTF-8, so it is in no project")?;
    hylla_runtime::start_scope(here)
        .project_key()
        .map(str::to_owned)
        .context("this folder is in no project: it is not there, or its project's key is not UTF-8")
}

/// The start components and start profiles of your own rows, or of the project `project`,
/// each as one row whose one field is its declaration, as `get` prints it.
async fn start_rows(db: &SettingsDb, project: Option<&str>) -> anyhow::Result<Vec<RowEntry>> {
    let declared = db
        .start_rows_declared(project)
        .await
        .context("read the start rows")?;
    Ok(declared
        .into_iter()
        .map(|row| RowEntry {
            fields: vec![FieldEntry {
                key: row.key.clone(),
                value: Some(row.declaration),
                source: Some(format!("settings:{}", row.key)),
            }],
            key: row.key,
        })
        .collect())
}

/// The key of every project that keeps start rows of its own, as `forget --project-key`
/// takes it.
async fn start_row_projects(db: &SettingsDb) -> anyhow::Result<RowEntry> {
    let projects = db
        .start_row_projects(None)
        .await
        .context("read the projects that keep start rows")?;
    let key = "start_row_projects";
    Ok(RowEntry {
        key: key.to_owned(),
        fields: vec![FieldEntry {
            key: key.to_owned(),
            value: Some(Json::from(projects.items)),
            source: None,
        }],
    })
}

/// Validates `row` for `key` and returns what to store.
fn checked(key: &str, row: &Json) -> anyhow::Result<Json> {
    match classify(key)? {
        RowKey::Component(component) => {
            let canonical = component.canonical(row)?;
            let mut cascade = Cascade::new();
            common::push_shipped_defaults(&mut cascade)?;
            cascade.push(hylla_config::component_layer([(
                key.to_owned(),
                canonical.clone(),
            )])?);
            component.validate(&cascade)?;
            Ok(canonical)
        }
        RowKey::Model(algo) => {
            let setting: AlgoModelSetting = serde_json::from_value(row.clone())
                .with_context(|| format!("`{key}` is not a model declaration"))?;
            setting.validate(algo)?;
            setting.to_layer_pairs(algo)?;
            Ok(serde_json::to_value(&setting)?)
        }
        RowKey::Provider(provider) => {
            let setting: ProviderSetting = serde_json::from_value(row.clone())
                .with_context(|| format!("`{key}` is not a provider declaration"))?;
            setting.validate(provider)?;
            setting.to_layer_pairs(provider)?;
            Ok(serde_json::to_value(&setting)?)
        }
    }
}

/// The storage key: the model and provider helpers own their prefixes.
fn storage_key(key: &str) -> anyhow::Result<String> {
    Ok(match classify(key)? {
        RowKey::Component(c) => c.key.to_owned(),
        RowKey::Model(algo) => model_setting_key(algo),
        RowKey::Provider(provider) => provider_setting_key(provider),
    })
}

async fn stored_row(db: &SettingsDb, key: &str) -> anyhow::Result<Option<Json>> {
    Ok(db
        .setting_get(key)
        .await
        .with_context(|| format!("read settings row `{key}`"))?
        .map(|e| e.value))
}

/// The row `set` would store for `patch` over what `db` holds under `key`,
/// validated; nothing is written. A component row merges `patch` over the
/// stored row; a model or provider row is replaced whole.
async fn prepare(db: &SettingsDb, key: &str, patch: &Json) -> anyhow::Result<Json> {
    let row = match classify(key)? {
        RowKey::Component(_) => {
            let stored = stored_row(db, key).await?;
            hylla_config::merge_row(key, stored.as_ref(), patch)?
        }
        RowKey::Model(_) | RowKey::Provider(_) => patch.clone(),
    };
    checked(key, &row)
}

async fn set(db: &SettingsDb, key: &str, patch: &Json) -> anyhow::Result<Json> {
    let row = prepare(db, key, patch).await?;
    db.setting_set(&storage_key(key)?, &row)
        .await
        .with_context(|| format!("write settings row `{key}`"))?;
    Ok(row)
}

async fn reset(db: &SettingsDb, key: &str, field: Option<&str>) -> anyhow::Result<bool> {
    let storage = storage_key(key)?;
    let Some(field) = field else {
        return Ok(db.setting_delete(&storage).await?);
    };
    let fields: &[&str] = match classify(key)? {
        RowKey::Component(c) => c.fields,
        RowKey::Model(_) => &hylla_config::models::MODEL_ENTRY_LEAF_FIELDS,
        RowKey::Provider(_) => &hylla_config::providers::PROVIDER_SETTING_FIELDS,
    };
    if !fields.contains(&field) {
        bail!(
            "`{field}` is not a field of `{key}`; its fields are {}",
            fields.join(", ")
        );
    }
    let Some(Json::Object(mut row)) = stored_row(db, &storage).await? else {
        return Ok(false);
    };
    if row.remove(field).is_none() {
        return Ok(false);
    }
    if row.is_empty() {
        return Ok(db.setting_delete(&storage).await?);
    }
    let row = checked(key, &Json::Object(row))?;
    db.setting_set(&storage, &row).await?;
    Ok(true)
}

fn source(provenance: &Provenance) -> String {
    match provenance {
        Provenance::Default => "shipped".to_owned(),
        other => other.to_string(),
    }
}

fn entries(fields: Vec<ResolvedField>) -> Vec<FieldEntry> {
    fields
        .into_iter()
        .map(|f| FieldEntry {
            key: f.key,
            value: f.value,
            source: f.provenance.as_ref().map(source),
        })
        .collect()
}

fn get(cascade: &Cascade, key: &str) -> anyhow::Result<RowEntry> {
    let fields = match classify(key)? {
        RowKey::Component(c) => {
            hylla_config::resolve_keys(cascade, c.fields.iter().map(|f| c.keypath(f)))?
        }
        RowKey::Model(_) | RowKey::Provider(_) => {
            hylla_config::resolve_keys(cascade, cascade.keys_with_prefix(&format!("{key}.")))?
        }
    };
    Ok(RowEntry {
        key: key.to_owned(),
        fields: entries(fields),
    })
}

fn list(cascade: &Cascade) -> anyhow::Result<Vec<RowEntry>> {
    let mut rows: Vec<RowEntry> = hylla_config::resolve_components(cascade)?
        .into_iter()
        .map(|(key, fields)| RowEntry {
            key: key.to_owned(),
            fields: entries(fields),
        })
        .collect();
    let mut declared = BTreeSet::new();
    for prefix in [MODEL_SETTING_PREFIX, PROVIDER_SETTING_PREFIX] {
        for dotted in cascade.keys_with_prefix(prefix) {
            if let Some((row, _)) = dotted[prefix.len()..].split_once('.') {
                declared.insert(format!("{prefix}{row}"));
            }
        }
    }
    for key in declared {
        rows.push(get(cascade, &key)?);
    }
    Ok(rows)
}

/// One resolved lagom document, ready to show. Short first: origin and note, then the
/// document itself only where one is asked for.
struct AssetView {
    key: String,
    origin: AssetOrigin,
    note: Option<String>,
    document: Json,
}

impl AssetView {
    fn row(self, with_document: bool) -> RowEntry {
        let source = match self.origin {
            AssetOrigin::Default => "shipped".to_owned(),
            AssetOrigin::Changed | AssetOrigin::Custom => format!("settings:{}", self.key),
        };
        let mut fields = vec![FieldEntry {
            key: format!("{}.origin", self.key),
            value: Some(Json::from(self.origin.as_str())),
            source: Some(source.clone()),
        }];
        if let Some(note) = self.note {
            fields.push(FieldEntry {
                key: format!("{}.note", self.key),
                value: Some(Json::from(note)),
                source: Some("shipped".to_owned()),
            });
        }
        if with_document {
            fields.push(FieldEntry {
                key: self.key.clone(),
                value: Some(self.document),
                source: Some(source),
            });
        }
        RowEntry {
            key: self.key,
            fields,
        }
    }
}

fn policy_view(entry: hylla_settings::LagomPolicyEntry) -> AssetView {
    AssetView {
        key: LagomAsset::Policy.key(&entry.name),
        origin: entry.origin,
        document: entry.document(),
        note: entry.note,
    }
}

fn deny_set_view(entry: hylla_settings::DenySetEntry) -> anyhow::Result<AssetView> {
    Ok(AssetView {
        key: LagomAsset::DenySet.key(&entry.name),
        origin: entry.origin,
        document: entry.document()?,
        note: entry.note,
    })
}

/// What a `concepts.analogy_policy` row holds, said once for every refusal.
const ANALOGY_POLICY_SHAPE: &str = "It takes {\"thresholds\": {\"<model id>\": \
     {\"embed\": <0 to 1>, \"judge\": <0 to 1>}}, \"budget\": <pairs, 1 or more>}";

/// The row a `concepts.analogy_policy` write names as read: `Some` for that
/// key, where `--expected` is required, and `None` for any other key, where
/// it is refused. `done` is what the refused verb would have done to the row:
/// `written` or `removed`.
fn analogy_expected(
    key: &str,
    expected: Option<String>,
    done: &str,
) -> anyhow::Result<Option<Json>> {
    match (key == CONCEPT_ANALOGY_POLICY_KEY, expected) {
        (true, Some(text)) => serde_json::from_str(&text).map(Some).map_err(|e| {
            anyhow::anyhow!(
                "Nothing was {done}: --expected is not JSON ({e}); pass the row exactly as \
                 `hylla settings get {key}` prints it."
            )
        }),
        (true, None) => bail!(
            "Nothing was {done}: `{key}` needs --expected, the row exactly as \
             `hylla settings get {key}` prints it (null when none is set)."
        ),
        (false, Some(_)) => {
            bail!("Nothing was {done}: --expected is taken only by `{CONCEPT_ANALOGY_POLICY_KEY}`.")
        }
        (false, None) => Ok(None),
    }
}

/// A refused `concepts.analogy_policy` write, in words that say what to do.
fn analogy_refusal(e: hylla_settings::SettingsError, key: &str, done: &str) -> anyhow::Error {
    // The refusal carries nothing beyond the fact itself, so the sentence
    // replaces it rather than trailing its own wording after this one.
    if let hylla_settings::SettingsError::ConceptAnalogyPolicyChanged { none_stored } = e {
        // With no row stored, the --expected given was never a read of this
        // row, so "changed since you read it" would not be true.
        if none_stored {
            return anyhow::anyhow!(
                "Nothing was {done}: the --expected value does not match what is stored, \
                 and no `{key}` row is stored; pass --expected null."
            );
        }
        return anyhow::anyhow!(
            "Nothing was {done} because `{key}` changed since you read it; run \
             `hylla settings get {key}` and pass what it prints as --expected."
        );
    }
    anyhow::Error::new(e).context(format!(
        "refused `{key}`; nothing was {done}. {ANALOGY_POLICY_SHAPE}"
    ))
}

/// The concept-link row whole, as `--expected` takes it: `null` when none is
/// set, which Hylla ships none of.
async fn get_concept_analogy_policy_row(env: &common::HostEnv) -> anyhow::Result<SettingsReport> {
    let db = common::settings_for_read(env).await?;
    let policy = db.concept_analogy_policy().await?;
    let source = policy
        .as_ref()
        .map(|_| format!("settings:{CONCEPT_ANALOGY_POLICY_KEY}"));
    Ok(SettingsReport::GetWhole {
        key: CONCEPT_ANALOGY_POLICY_KEY.to_owned(),
        row: serde_json::to_value(policy)?,
        source,
    })
}

/// The concept-link thresholds and budget, each with where it comes from.
/// Hylla ships none, so an absent row reads as unset on every root.
async fn get_concept_analogy_policy(env: &common::HostEnv) -> anyhow::Result<RowEntry> {
    let db = common::settings_for_read(env).await?;
    let policy = db.concept_analogy_policy().await?;
    let source = policy
        .as_ref()
        .map(|_| format!("settings:{CONCEPT_ANALOGY_POLICY_KEY}"));
    let (thresholds, budget) = match policy {
        Some(p) => (
            Some(serde_json::to_value(&p.thresholds)?),
            Some(Json::from(p.budget.get())),
        ),
        None => (None, None),
    };
    Ok(RowEntry {
        key: CONCEPT_ANALOGY_POLICY_KEY.to_owned(),
        fields: vec![
            FieldEntry {
                key: format!("{CONCEPT_ANALOGY_POLICY_KEY}.thresholds"),
                value: thresholds,
                source: source.clone(),
            },
            FieldEntry {
                key: format!("{CONCEPT_ANALOGY_POLICY_KEY}.budget"),
                value: budget,
                source,
            },
        ],
    })
}

/// Stores the attachment size limit, a whole row, after the same typed reader
/// every attach uses accepts it: an unknown field or a zero writes nothing.
async fn set_attachment_limits(db: &SettingsDb, value: &str) -> anyhow::Result<Json> {
    let limits: AttachmentLimits = serde_json::from_str(value).with_context(|| {
        format!("`{ATTACHMENT_LIMITS_KEY}` takes {{\"max_bytes\": <bytes, above 0>}}")
    })?;
    db.attachment_limits_set(&limits).await?;
    let stored = db
        .attachment_limits()
        .await?
        .context("the attachment limit is absent after it was saved")?;
    Ok(serde_json::to_value(stored)?)
}

/// The attachment size limit and where it comes from. A root with no
/// `settings.db` yet reads the shipped limit, which its first open seeds; a
/// removed row reads as unset, which refuses every attach.
async fn get_attachment_limits(env: &common::HostEnv) -> anyhow::Result<RowEntry> {
    let db = common::settings_for_read(env).await?;
    let (value, source) = match db.attachment_limits().await? {
        Some(limits) => (
            Some(limits.max_bytes.get()),
            Some(format!("settings:{ATTACHMENT_LIMITS_KEY}")),
        ),
        None if !common::settings_db_exists(env)? => (
            Some(shipped_attachment_limits()?.max_bytes.get()),
            Some("shipped".to_owned()),
        ),
        None => (None, None),
    };
    Ok(RowEntry {
        key: ATTACHMENT_LIMITS_KEY.to_owned(),
        fields: vec![FieldEntry {
            key: format!("{ATTACHMENT_LIMITS_KEY}.max_bytes"),
            value: value.map(Json::from),
            source,
        }],
    })
}

/// Stores the default board recipients, a whole row, after the same check
/// every board write uses accepts them: an empty list, or a blank, padded or
/// repeated name, writes nothing.
async fn set_board_recipients(db: &SettingsDb, value: &str) -> anyhow::Result<Json> {
    let recipients: BoardRecipients = serde_json::from_str(value).with_context(|| {
        format!("`{BOARD_RECIPIENTS_KEY}` takes {{\"default\": [\"<name>\", ...]}}")
    })?;
    db.board_recipients_set(&recipients).await?;
    let stored = db
        .board_recipients()
        .await?
        .context("the board recipients are absent after they were saved")?;
    Ok(serde_json::to_value(stored)?)
}

/// The default board recipients and where they come from. A root with no
/// `settings.db` yet reads the shipped list, which its first open seeds; a
/// removed row reads as unset.
async fn get_board_recipients(env: &common::HostEnv) -> anyhow::Result<RowEntry> {
    let db = common::settings_for_read(env).await?;
    let (value, source) = match db.board_recipients().await? {
        Some(recipients) => (
            Some(recipients.default),
            Some(format!("settings:{BOARD_RECIPIENTS_KEY}")),
        ),
        None if !common::settings_db_exists(env)? => (
            Some(shipped_board_recipients()?.default),
            Some("shipped".to_owned()),
        ),
        None => (None, None),
    };
    Ok(RowEntry {
        key: BOARD_RECIPIENTS_KEY.to_owned(),
        fields: vec![FieldEntry {
            key: format!("{BOARD_RECIPIENTS_KEY}.default"),
            value: value.map(Json::from),
            source,
        }],
    })
}

/// Stores the board's older names, a whole row, after the check every bind
/// and send relies on: a name meaning two sessions, or a held name whose
/// meaning would change, writes nothing. `sessions` is the board sessions
/// folder the serves hold their names in.
async fn set_board_aliases(
    db: &SettingsDb,
    sessions: &std::path::Path,
    value: &str,
) -> anyhow::Result<Json> {
    let aliases: BoardAliases = serde_json::from_str(value).with_context(|| {
        format!("`{BOARD_ALIASES_KEY}` takes {{\"aliases\": {{\"<older name>\": \"<name>\"}}}}")
    })?;
    db.board_aliases_set(sessions, &aliases).await?;
    Ok(serde_json::to_value(db.board_aliases().await?)?)
}

/// The board's older names and where they come from. A root with no
/// `settings.db` yet reads the shipped ones, which its first open seeds; a
/// removed row reads as unset.
async fn get_board_aliases(env: &common::HostEnv) -> anyhow::Result<RowEntry> {
    let db = common::settings_for_read(env).await?;
    let stored = db.setting_get(BOARD_ALIASES_KEY).await?.is_some();
    let (value, source) = if stored {
        (
            Some(db.board_aliases().await?.aliases),
            Some(format!("settings:{BOARD_ALIASES_KEY}")),
        )
    } else if !common::settings_db_exists(env)? {
        (
            Some(shipped_board_aliases()?.aliases),
            Some("shipped".to_owned()),
        )
    } else {
        (None, None)
    };
    Ok(RowEntry {
        key: BOARD_ALIASES_KEY.to_owned(),
        fields: vec![FieldEntry {
            key: format!("{BOARD_ALIASES_KEY}.aliases"),
            value: value.map(serde_json::to_value).transpose()?,
            source,
        }],
    })
}

/// Stores how many days a session stays in the recipient picker after it last
/// connected, a whole row; a window of no days writes nothing.
async fn set_board_sessions(db: &SettingsDb, value: &str) -> anyhow::Result<Json> {
    let sessions: BoardSessions = serde_json::from_str(value).with_context(|| {
        format!("`{BOARD_SESSIONS_KEY}` takes {{\"shown_days\": <days, 1 or more>}}")
    })?;
    db.board_sessions_set(&sessions).await?;
    Ok(serde_json::to_value(db.board_sessions().await?)?)
}

/// The recipient picker's window and where it comes from. A root with no
/// `settings.db` yet reads the shipped one, which its first open seeds; an
/// absent row reads as unset, and the picker refuses to list sessions until
/// one is declared.
async fn get_board_sessions(env: &common::HostEnv) -> anyhow::Result<RowEntry> {
    let db = common::settings_for_read(env).await?;
    let (value, source) = match db.board_sessions().await? {
        Some(declared) => (
            Some(declared.shown_days),
            Some(format!("settings:{BOARD_SESSIONS_KEY}")),
        ),
        None if !common::settings_db_exists(env)? => (
            Some(shipped_board_sessions()?.shown_days),
            Some("shipped".to_owned()),
        ),
        None => (None, None),
    };
    Ok(RowEntry {
        key: BOARD_SESSIONS_KEY.to_owned(),
        fields: vec![FieldEntry {
            key: format!("{BOARD_SESSIONS_KEY}.shown_days"),
            value: value.map(serde_json::to_value).transpose()?,
            source,
        }],
    })
}

/// Stores the board's fresh-or-kept switch, a whole row; a spelling that is
/// neither writes nothing.
async fn set_board_fresh_or_kept(db: &SettingsDb, value: &str) -> anyhow::Result<Json> {
    let declared: BoardFreshOrKept = serde_json::from_str(value).with_context(|| {
        format!("`{BOARD_FRESH_OR_KEPT_KEY}` takes {{\"agents\": \"fresh\" or \"kept\"}}")
    })?;
    db.board_fresh_or_kept_set(&declared).await?;
    Ok(serde_json::to_value(db.board_fresh_or_kept().await?)?)
}

/// The board's fresh-or-kept switch and where it comes from. A root with no
/// `settings.db` yet reads the shipped one, which its first open seeds; an
/// absent row reads as unset, and Hylla refuses to tell fresh from kept until
/// one is declared.
async fn get_board_fresh_or_kept(env: &common::HostEnv) -> anyhow::Result<RowEntry> {
    let db = common::settings_for_read(env).await?;
    let (value, source) = match db.board_fresh_or_kept().await? {
        Some(declared) => (
            Some(declared.agents),
            Some(format!("settings:{BOARD_FRESH_OR_KEPT_KEY}")),
        ),
        None if !common::settings_db_exists(env)? => (
            Some(shipped_board_fresh_or_kept()?.agents),
            Some("shipped".to_owned()),
        ),
        None => (None, None),
    };
    Ok(RowEntry {
        key: BOARD_FRESH_OR_KEPT_KEY.to_owned(),
        fields: vec![FieldEntry {
            key: format!("{BOARD_FRESH_OR_KEPT_KEY}.agents"),
            value: value.map(serde_json::to_value).transpose()?,
            source,
        }],
    })
}

/// Stores which columns settle a card, a whole row, after the check its reader makes.
async fn set_board_settled(db: &SettingsDb, value: &str) -> anyhow::Result<Json> {
    let settled: BoardSettled = serde_json::from_str(value).with_context(|| {
        format!("`{BOARD_SETTLED_KEY}` takes {{\"settled_columns\": [\"<column>\", …]}}")
    })?;
    db.board_settled_set(&settled).await?;
    let stored = db
        .board_settled()
        .await?
        .context("the settled columns are absent after they were saved")?;
    Ok(serde_json::to_value(stored)?)
}

/// Which columns settle a card and where that comes from. A root with no `settings.db` yet
/// reads the shipped ones, which its first open seeds; a removed row reads as unset, and an
/// edit leaving out a card link is refused until one is declared.
async fn get_board_settled(env: &common::HostEnv) -> anyhow::Result<RowEntry> {
    let db = common::settings_for_read(env).await?;
    let (value, source) = match db.board_settled().await? {
        Some(declared) => (
            Some(declared.settled_columns),
            Some(format!("settings:{BOARD_SETTLED_KEY}")),
        ),
        None if !common::settings_db_exists(env)? => (
            Some(shipped_board_settled()?.settled_columns),
            Some("shipped".to_owned()),
        ),
        None => (None, None),
    };
    Ok(RowEntry {
        key: BOARD_SETTLED_KEY.to_owned(),
        fields: vec![FieldEntry {
            key: format!("{BOARD_SETTLED_KEY}.settled_columns"),
            value: value.map(serde_json::to_value).transpose()?,
            source,
        }],
    })
}

/// The queue accepts only a complete declaration that its own reader accepts and
/// that [`BoardQueue::check_set`] takes, the same rule the agent's door runs.
async fn set_board_queue(db: &SettingsDb, value: &str) -> anyhow::Result<Json> {
    let queue: BoardQueue = serde_json::from_str(value).map_err(|e| invalid(BOARD_QUEUE_KEY, e))?;
    queue.check_set(&db.board_names().await?)?;
    db.setting_set(BOARD_QUEUE_KEY, &serde_json::to_value(&queue)?)
        .await?;
    let stored = db
        .board_queue()
        .await?
        .context("the board queue is absent after it was saved")?;
    Ok(serde_json::to_value(stored)?)
}

/// Missing declarations stay unset, never replaced with a shipped queue on read.
async fn get_board_queue(env: &common::HostEnv) -> anyhow::Result<RowEntry> {
    let db = common::settings_for_read(env).await?;
    board_queue_row(db.board_queue().await?)
}

fn board_queue_row(queue: Option<BoardQueue>) -> anyhow::Result<RowEntry> {
    let source = queue
        .as_ref()
        .map(|_| format!("settings:{BOARD_QUEUE_KEY}"));
    let names = serde_json::to_value(shipped_board_queue()?)?;
    let stored = queue.map(serde_json::to_value).transpose()?;
    let fields = names
        .as_object()
        .context("the shipped board queue is not an object")?
        .keys()
        .map(|name| FieldEntry {
            key: format!("{BOARD_QUEUE_KEY}.{name}"),
            value: stored.as_ref().and_then(|row| row.get(name)).cloned(),
            source: source.clone(),
        })
        .collect();
    Ok(RowEntry {
        key: BOARD_QUEUE_KEY.to_owned(),
        fields,
    })
}

/// Stores the whole phone link row through the same check the desktop's
/// Pairing panel and MCP use: a missing field or a refused value writes
/// nothing.
/// Returns the row as stored and one plain line per group of fields that
/// changed.
async fn set_phone_link(db: &SettingsDb, value: &str) -> anyhow::Result<(Json, Vec<String>)> {
    let link: PhoneLink = serde_json::from_str(value).with_context(|| {
        format!(
            "`{PHONE_LINK_KEY}` takes the whole row; `hylla settings get {PHONE_LINK_KEY}` shows it"
        )
    })?;
    // What the link ran with before, only to say what changed: a stored row
    // too broken to read is one this write replaces, and is then described
    // as no link at all rather than stopping the write that repairs it.
    let before = db.phone_link_as_launched().await.ok().flatten();
    db.phone_link_set(&link).await?;
    let stored = db
        .phone_link()
        .await?
        .context("the phone link is absent after it was saved")?;
    let changed = phone_link_changes(before.as_ref(), &stored)?;
    Ok((serde_json::to_value(stored)?, changed))
}

/// Tuning fields a success line names one by one; more are counted.
const TUNING_NAMED: usize = 3;

/// Characters a success line may take: 80, less the two it is indented by.
const SET_LINE_ROOM: usize = 78;

/// One plain line per group of `after`'s fields that differs from `before`:
/// on/off and address, commands, then tuning. Never the whole row.
fn phone_link_changes(
    before: Option<&PhoneLink>,
    after: &PhoneLink,
) -> anyhow::Result<Vec<String>> {
    let state = |link: &PhoneLink| match (link.enabled, &link.listen) {
        (true, Some(at)) => format!("on, listening on {at}"),
        (true, None) => "on".to_owned(),
        (false, _) => "off".to_owned(),
    };
    let commands =
        |link: &PhoneLink| import::commands_allowed(link.commands.iter().map(String::as_str));
    // A line too long for the room drops what it was, never what it is now.
    let was = |head: &str, now: String, then: Option<String>, sep: &str| {
        let line = format!("{head}: {now}");
        match then {
            Some(then) => {
                let full = format!("{line} (was{sep} {then})");
                if full.chars().count() <= SET_LINE_ROOM {
                    full
                } else {
                    line
                }
            }
            None => line,
        }
    };
    let mut lines = Vec::new();
    if before.is_none_or(|b| (b.enabled, &b.listen) != (after.enabled, &after.listen)) {
        lines.push(was("phone link", state(after), before.map(state), ""));
    }
    // What the phone may run: one of those it always may is no change.
    let names = |link: &PhoneLink| {
        link.commands
            .iter()
            .filter(|name| !VIEW_AND_TYPE.contains(&name.as_str()))
            .cloned()
            .collect::<BTreeSet<_>>()
    };
    if before.is_none_or(|b| names(b) != names(after)) {
        lines.push(was("commands", commands(after), before.map(commands), ":"));
    }
    let after_tuning = serde_json::to_value(&after.tuning)?;
    let before_tuning = before
        .map(|b| serde_json::to_value(&b.tuning))
        .transpose()?;
    match (&before_tuning, &after_tuning) {
        (None, _) => lines.push("tuning: saved".to_owned()),
        (Some(Json::Object(then)), Json::Object(now)) => {
            let differ: Vec<(&String, &Json, Option<&Json>)> = now
                .iter()
                .filter(|(name, value)| then.get(*name) != Some(*value))
                .map(|(name, value)| (name, value, then.get(name)))
                .collect();
            let counted = format!(
                "tuning: {} values changed (see them: hylla settings get {PHONE_LINK_KEY})",
                differ.len()
            );
            if differ.len() > TUNING_NAMED {
                lines.push(counted);
            } else if !differ.is_empty() {
                let each: Vec<String> = differ
                    .into_iter()
                    .map(|(name, now, then)| match (then, now) {
                        (Some(then), now) if !now.is_array() => format!("{name} {then} to {now}"),
                        _ => name.clone(),
                    })
                    .collect();
                let named = format!("tuning: {}", each.join(", "));
                lines.push(if named.chars().count() <= SET_LINE_ROOM {
                    named
                } else {
                    counted
                });
            }
        }
        _ => bail!("the `{PHONE_LINK_KEY}` tuning is not an object"),
    }
    Ok(lines)
}

/// The phone link the next launch runs with, and where it comes from.
async fn get_phone_link(env: &common::HostEnv) -> anyhow::Result<RowEntry> {
    let db = common::settings_for_read(env).await?;
    let stored = db.setting_get(PHONE_LINK_KEY).await?.is_some();
    let link = db.phone_link_as_launched().await?;
    let source = match (&link, stored) {
        (None, _) => None,
        (Some(_), true) => Some(format!("settings:{PHONE_LINK_KEY}")),
        (Some(_), false) => Some("shipped".to_owned()),
    };
    Ok(RowEntry {
        key: PHONE_LINK_KEY.to_owned(),
        fields: vec![FieldEntry {
            key: PHONE_LINK_KEY.to_owned(),
            value: link.map(serde_json::to_value).transpose()?,
            source,
        }],
    })
}

/// Stores a whole lagom document from the text the user typed and returns it as stored.
async fn set_asset(
    db: &SettingsDb,
    kind: LagomAsset,
    name: &str,
    document: &str,
) -> anyhow::Result<Json> {
    Ok(match kind {
        LagomAsset::Policy => db.lagom_policy_set(name, document).await?.document(),
        LagomAsset::DenySet => db.deny_set_set(name, document).await?.document()?,
    })
}

async fn get_asset(db: &SettingsDb, kind: LagomAsset, name: &str) -> anyhow::Result<RowEntry> {
    let view = match kind {
        LagomAsset::Policy => db.lagom_policy(name).await?.map(policy_view),
        LagomAsset::DenySet => db.deny_set(name).await?.map(deny_set_view).transpose()?,
    };
    let Some(view) = view else {
        bail!("no {kind} named `{name}`; `hylla settings list` shows the declared names");
    };
    Ok(view.row(true))
}

/// A stored row that fails the write rule: shown, never hidden, so one bad row cannot take the
/// rest of the listing with it. Spawns naming it still refuse.
fn corrupt_row(bad: CorruptAsset) -> RowEntry {
    let source = Some(format!("settings:{}", bad.key));
    RowEntry {
        fields: vec![
            FieldEntry {
                key: format!("{}.origin", bad.key),
                value: Some(Json::from("invalid")),
                source: source.clone(),
            },
            FieldEntry {
                key: format!("{}.error", bad.key),
                value: Some(Json::from(format!(
                    "{}; fix it with `hylla settings set {}` or `hylla settings reset {}`",
                    bad.reason, bad.key, bad.key
                ))),
                source,
            },
        ],
        key: bad.key,
    }
}

/// Every lagom policy, then every deny set, by name: origin and note only. A row that fails
/// the write rule is listed as invalid with its reason.
async fn list_assets(db: &SettingsDb) -> anyhow::Result<Vec<RowEntry>> {
    let policies = db.lagom_policies().await?;
    let mut rows: Vec<RowEntry> = policies
        .entries
        .into_iter()
        .map(|e| policy_view(e).row(false))
        .collect();
    rows.extend(policies.corrupt.into_iter().map(corrupt_row));
    let deny_sets = db.deny_sets().await?;
    for entry in deny_sets.entries {
        rows.push(deny_set_view(entry)?.row(false));
    }
    rows.extend(deny_sets.corrupt.into_iter().map(corrupt_row));
    Ok(rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    /// A set that replaced a stored row that did not read says so, and lists no field.
    ///
    /// Red: in `SettingsReport::human`, drop the `previous: None` arm of `SetStartRow`.
    #[test]
    fn a_replace_of_a_row_that_did_not_read_says_so() {
        let stored = json!({ "words": [[{ "text": "claude" }]] });
        let report = start_row_report(
            "start_components/tool".to_owned(),
            StartRowSet {
                stored: stored.clone(),
                made: false,
                previous: None,
            },
        );
        assert_eq!(
            report.human(),
            format!("replaced start_components/tool: {stored}\n  the stored row did not read")
        );
        let shown = serde_json::to_value(&report).expect("JSON");
        assert_eq!(shown["previous"], Json::Null, "{shown}");
        assert_eq!(shown["made"], json!(false), "{shown}");
    }

    #[test]
    fn classification_distinguishes_unknown_and_special_rows() {
        let unknown = classify("notfy").err().expect("unknown row").to_string();
        assert!(unknown.contains("not a settings row"), "{unknown}");
        assert!(unknown.contains("notify"), "{unknown}");
        let special = classify(PHONE_LINK_KEY)
            .err()
            .expect("special row needs its operation handler")
            .to_string();
        assert!(special.contains("is a settings row"), "{special}");
        assert!(special.contains("does not support"), "{special}");
        assert!(!special.contains("use one of"), "{special}");
    }

    #[tokio::test]
    async fn board_queue_set_validates_and_reset_value_restores_the_shipped_row() {
        let db = SettingsDb::open_in_memory().await.expect("settings");
        let absent = board_queue_row(db.board_queue().await.expect("read")).expect("row");
        assert!(!absent.fields.is_empty());
        assert!(
            absent
                .fields
                .iter()
                .all(|f| f.value.is_none() && f.source.is_none())
        );
        let shipped = shipped_board_queue().expect("seed");
        let mut changed = shipped.clone();
        changed.states[0].name = "custom_wait".into();
        changed.triggers = vec![hylla_settings::QueueTrigger::Released];
        changed.quiet_seconds += 1;
        let value = serde_json::to_string(&changed).expect("JSON");
        assert_eq!(
            set_board_queue(&db, &value).await.expect("set"),
            json!(changed)
        );
        let mut bad = json!(changed);
        bad["quiet_seconds"] = json!(0);
        assert!(set_board_queue(&db, &bad.to_string()).await.is_err());
        assert_eq!(db.board_queue().await.expect("read"), Some(changed));
        set_board_queue(&db, &serde_json::to_string(&shipped).expect("JSON"))
            .await
            .expect("restore shipped");
        assert_eq!(db.board_queue().await.expect("read"), Some(shipped));
        db.setting_set(BOARD_QUEUE_KEY, &json!({}))
            .await
            .expect("corrupt");
        assert!(db.board_queue().await.is_err());
    }

    /// The person's door refuses each `holds_by` the agent's door refuses, with the same
    /// words, and writes nothing; a bare string is one name at both doors.
    /// Red: in `set_board_queue`, change `queue.check_set(&db.board_names().await?)?;` to
    /// `queue.check()?;`.
    #[tokio::test]
    async fn board_queue_set_refuses_each_holds_by_the_agents_door_refuses() {
        let db = SettingsDb::open_in_memory().await.expect("settings");
        db.seed_default_board_queue().await.expect("seed");
        let before = db.board_queue().await.expect("read");
        let shipped = json!(shipped_board_queue().expect("seed"));
        let key = format!("sk-ant-{}", "a".repeat(24));
        for (holds_by, words) in [
            (json!([]), "holds_by is empty"),
            (
                json!(["orch", "{type}"]),
                "holds_by entry 2 is not a name pattern",
            ),
            (json!("orch{n}"), "is one name, and a name holds no slot"),
            (json!(["orch{n}", "orch{n}"]), "twice"),
            (json!(["orch", "queue"]), "matches writes_as \"queue\""),
            (
                json!(["orch", key.clone()]),
                "holds_by entry 2 looks like a key",
            ),
        ] {
            let mut value = shipped.clone();
            value["holds_by"] = holds_by.clone();
            let refused = set_board_queue(&db, &value.to_string())
                .await
                .expect_err(words);
            assert!(refused.to_string().contains(words), "{words}: {refused}");
            assert!(!refused.to_string().contains(&key), "{refused}");
            assert_eq!(db.board_queue().await.expect("read"), before, "{holds_by}");
        }
        let mut one = shipped;
        one["holds_by"] = json!("orch");
        let stored = set_board_queue(&db, &one.to_string())
            .await
            .expect("one name");
        assert_eq!(stored["holds_by"], json!("orch"));
    }

    /// The person's own route refuses a holder and writer that aliases make one
    /// name, the same as the agent's does, and the row stays as it was.
    #[tokio::test]
    async fn board_queue_set_refuses_a_holder_and_writer_aliases_make_one_name() {
        let db = SettingsDb::open_in_memory().await.expect("settings");
        db.seed_default_board_queue().await.expect("seed");
        let before = db.board_queue().await.expect("read");
        let shipped = shipped_board_queue().expect("seed");
        let value = serde_json::to_string(&shipped).expect("JSON");
        for (alias, to) in [("queue", "orch"), ("orch", "queue")] {
            db.setting_set(
                hylla_settings::BOARD_ALIASES_KEY,
                &json!({"aliases": {alias: to}}),
            )
            .await
            .expect("aliases");
            let refused = set_board_queue(&db, &value).await.expect_err(alias);
            assert!(refused.to_string().contains("mean one name"), "{refused}");
            assert_eq!(db.board_queue().await.expect("read"), before, "{alias}");
        }
        db.setting_set(
            hylla_settings::BOARD_ALIASES_KEY,
            &json!({"aliases": {"b-old": "b-new"}}),
        )
        .await
        .expect("aliases");
        set_board_queue(&db, &value).await.expect("the control");
    }

    /// The review names only what changed, one field per line, so the reader never scans an
    /// unchanged declaration for the difference.
    #[test]
    fn review_shows_only_the_changed_fields() {
        let report = SettingsReport::Review {
            rows: vec![ShippedDifference {
                id: "agent_routes/enrichment".into(),
                set: "agent_routes".into(),
                key: "enrichment".into(),
                yours: json!({"model": "sonnet", "upstream_command": "hylla"}),
                shipped: json!({"model": "sonnet", "upstream_command": "{hylla}", "effort": "low"}),
            }],
        };
        assert_eq!(
            report.human(),
            "1 setting(s) differ from the new defaults.\n\n\
             agent_routes/enrichment\n  \
             effort\n    yours:       not set\n    new default: \"low\"\n  \
             upstream_command\n    yours:       \"hylla\"\n    new default: \"{hylla}\"\n  \
             take the default: hylla settings reset agent_routes/enrichment"
        );
    }

    /// A saved phone link is told back as one short line per group that
    /// changed, never the whole row: on/off and address, commands, tuning.
    #[test]
    fn a_saved_phone_link_says_one_line_per_changed_group() {
        let shipped = hylla_settings::shipped_phone_link().expect("the seed parses");
        let mut after = shipped.clone();
        after.enabled = true;
        after.listen = Some("100.64.0.1:4960".into());
        // One the phone may always run is not counted.
        after.commands = vec!["fs_read_file".into(), "pty_open".into(), "pty_write".into()];
        after.tuning.typing_hold_ms = 500;
        let human = |changed: Vec<String>| {
            SettingsReport::SetPhoneLink {
                key: PHONE_LINK_KEY.into(),
                stored: json!({}),
                changed,
            }
            .human()
        };
        assert_eq!(
            human(phone_link_changes(Some(&shipped), &after).expect("compare")),
            format!(
                "saved phone_link:\n  \
                 phone link: on, listening on 100.64.0.1:4960 (was off)\n  \
                 commands: 2 beyond view and type (was: {})\n  \
                 tuning: typing_hold_ms {} to 500",
                if shipped.commands.is_empty() {
                    "view and type only".to_owned()
                } else {
                    format!("{} beyond view and type", shipped.commands.len())
                },
                shipped.tuning.typing_hold_ms
            )
        );
        let mut only_always = after.clone();
        only_always.commands = VIEW_AND_TYPE.iter().map(|n| (*n).to_owned()).collect();
        assert_eq!(
            phone_link_changes(Some(&after), &only_always).expect("compare"),
            ["commands: view and type only (was: 2 beyond view and type)"]
        );
        assert_eq!(
            phone_link_changes(Some(&shipped), &only_always)
                .expect("compare")
                .iter()
                .filter(|line| line.starts_with("commands"))
                .count(),
            usize::from(!shipped.commands.is_empty()),
            "allowing only what is always allowed is no change from an empty list"
        );
        assert_eq!(
            human(phone_link_changes(Some(&after), &after).expect("compare")),
            "saved phone_link: nothing changed"
        );
        let mut many = after.clone();
        many.tuning.osc_max_bytes += 1;
        many.tuning.reply_hold_max += 1;
        many.tuning.typing_queue_max += 1;
        many.tuning.origins.push("a://b".into());
        assert_eq!(
            phone_link_changes(Some(&after), &many).expect("compare"),
            ["tuning: 4 values changed (see them: hylla settings get phone_link)"]
        );
        let none = phone_link_changes(None, &after).expect("compare");
        assert_eq!(none.len(), 3, "{none:?}");
        assert!(
            none.iter()
                .all(|line| !line.contains('{') && line.chars().count() <= SET_LINE_ROOM)
        );
    }

    /// Every success line, as printed with its indent, fits in 80
    /// characters, whatever the values: a long address drops what it was, and
    /// tuning too long to name is counted.
    #[test]
    fn a_saved_phone_link_line_never_passes_80_characters() {
        let shipped = hylla_settings::shipped_phone_link().expect("the seed parses");
        let mut before = shipped.clone();
        before.enabled = true;
        before.listen = Some("[fd7a:115c:a1e0:ab12:4843:cd96:6258:b240]:4960".into());
        let mut after = before.clone();
        after.listen = Some("[fd7a:115c:a1e0:ab12:4843:cd96:6258:b241]:4961".into());
        after.commands = (0..300).map(|n| format!("command_{n}")).collect();
        after.tuning.typing_hold_ms += 100_000;
        after.tuning.osc_max_bytes += 100_000_000;
        after.tuning.reply_hold_max += 100_000;
        let text = SettingsReport::SetPhoneLink {
            key: PHONE_LINK_KEY.into(),
            stored: json!({}),
            changed: phone_link_changes(Some(&before), &after).expect("compare"),
        }
        .human();
        assert_eq!(text.lines().count(), 4, "{text}");
        for line in text.lines() {
            assert!(line.chars().count() <= 80, "{line:?} in:\n{text}");
        }
        assert!(
            text.contains("\n  phone link: on, listening on [fd7a:"),
            "{text}"
        );
        assert!(
            text.contains("\n  commands: 300 beyond view and type (was: view and type only)"),
            "{text}"
        );
        assert!(text.contains("\n  tuning: 3 values changed"), "{text}");
    }

    /// An import's first line never contradicts the lists below it: one that
    /// moved no row but listed phone link keys says why nothing was written.
    #[test]
    fn an_imports_first_line_agrees_with_the_lists_after_it() {
        let report = |rows: Vec<import::ImportedRow>, already: &[&str], old: &[&str]| {
            SettingsReport::Imported {
                file: "/d/desktop-settings.toml".into(),
                renamed_to: "/d/desktop-settings.toml.imported".into(),
                rows,
                already_in_phone_link: already.iter().map(|k| (*k).to_owned()).collect(),
                old_default_not_carried: old.iter().map(|k| (*k).to_owned()).collect(),
                removed_phone_link_file: None,
                removed_record_of_no_file: None,
                kept_phone_link_file: None,
                kept_phone_link_file_because: None,
            }
            .human()
        };
        // The file's path on its own line, then what became of its values.
        let first = |text: String| {
            let lines: Vec<&str> = text.lines().take(3).collect();
            assert_eq!(
                lines[..2],
                ["Imported this file:", "  /d/desktop-settings.toml"]
            );
            lines[2].to_owned()
        };
        let (a, o) = (
            &["remote_terminal.origins"][..],
            &["remote_terminal.bind"][..],
        );
        let every = "Every phone link value in it";
        assert_eq!(
            first(report(vec![], a, o)),
            format!("{every} is already in Hylla or was an old default.")
        );
        assert_eq!(
            first(report(vec![], a, &[])),
            format!("{every} is already in Hylla.")
        );
        assert_eq!(
            first(report(vec![], &[], o)),
            format!("{every} was an old default.")
        );
        assert_eq!(first(report(vec![], &[], &[])), "It holds no settings.");
        assert!(report(vec![], a, o).contains("\nNothing was written to settings.db.\n"));
        let row = import::ImportedRow {
            row: "explorer".into(),
            keys: vec!["explorer.protected_paths".into()],
            stored: json!({}),
        };
        assert_eq!(first(report(vec![row], a, o)), "Moved into settings.db:");
    }

    /// The last shipped template's command list counts only what it allows
    /// beyond view and type: 116 names, 7 of them always allowed.
    #[test]
    fn the_last_shipped_command_list_counts_109_beyond_view_and_type() {
        let table: std::collections::BTreeMap<String, Vec<Json>> = serde_json::from_str(
            include_str!("../../../hylla-config/src/retired_remote_terminal.json"),
        )
        .expect("the table");
        let last = table["commands"].last().expect("a list").clone();
        assert_eq!(last.as_array().expect("names").len(), 116);
        let mut link = hylla_settings::shipped_phone_link().expect("the seed parses");
        link.commands = serde_json::from_value(last).expect("names");
        let lines = phone_link_changes(None, &link).expect("compare");
        assert!(
            lines.contains(&"commands: 109 beyond view and type".to_owned()),
            "{lines:?}"
        );
    }
}
