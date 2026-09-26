//! `hylla settings {set,get,list,reset}`: the operator door onto `settings.db`
//! rows, so no host needs a config file (DL-390).
//!
//! Every write validates BEFORE it lands, through the resolver that later reads
//! the row, and a refusal writes nothing. Read verbs never create
//! `settings.db`: resolving what is declared must not mint state.

use std::collections::BTreeSet;

use anyhow::{Context, bail};
use camino::Utf8Path;
use hylla_config::{
    AlgoModelSetting, Cascade, Component, Provenance, ProviderSetting, ResolvedField,
};
use hylla_settings::{
    MODEL_SETTING_PREFIX, PROVIDER_SETTING_PREFIX, SettingsDb, model_setting_key,
    provider_setting_key,
};
use serde::Serialize;
use serde_json::Value as Json;

use crate::cmd::common;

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
    /// Stores a row. `notify` and `board.channel` merge the given fields over
    /// the stored row; `models.<algo>` and `providers.<id>` replace it whole.
    Set {
        /// `notify`, `board.channel`, `models.<algo>` or `providers.<id>`.
        key: String,
        /// A JSON object. In a merge, `null` removes a field.
        value: String,
    },
    /// Shows each field's resolved value and where it came from.
    Get {
        /// The row key.
        key: String,
    },
    /// Shows every component and every model and provider row, resolved.
    List,
    /// Deletes a row, or one field of it.
    Reset {
        /// The row key.
        key: String,
        /// One field to remove; omit to delete the whole row.
        field: Option<String>,
    },
}

/// One resolved field for `--json`.
#[derive(Debug, Serialize, PartialEq)]
pub struct FieldEntry {
    /// Dotted key.
    pub key: String,
    /// Resolved value; `null` when nothing declares it.
    pub value: Option<Json>,
    /// `shipped`, `settings:<row>`, `env:<VAR>` or `file:<path>`; `null` when
    /// nothing declares it.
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
    /// `get`.
    Get(RowEntry),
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
            Self::Get(r) => row(r),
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
        }
    }
}

/// Which kind of row a key names.
enum RowKey<'a> {
    Component(&'static Component),
    Model(&'a str),
    Provider(&'a str),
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
    let components: Vec<&str> = hylla_config::COMPONENTS.iter().map(|c| c.key).collect();
    bail!(
        "`{key}` is not a settings row; use one of {}, models.<algo> or providers.<id>",
        components.join(", ")
    )
}

/// Runs a `settings` action.
pub async fn run(
    config_path: Option<&Utf8Path>,
    args: SettingsArgs,
) -> anyhow::Result<SettingsReport> {
    match args.action {
        SettingsAction::Set { key, value } => {
            let patch: Json = serde_json::from_str(&value)
                .with_context(|| format!("`{key}`: the value is not JSON"))?;
            let db = common::open_settings_db(config_path).await?;
            let stored = set(&db, &key, &patch)
                .await
                .with_context(|| format!("refused `{key}`; nothing was written"))?;
            Ok(SettingsReport::Set { key, stored })
        }
        SettingsAction::Get { key } => {
            let cascade = common::build_cascade_with_settings(config_path).await?;
            Ok(SettingsReport::Get(get(&cascade, &key)?))
        }
        SettingsAction::List => {
            let cascade = common::build_cascade_with_settings(config_path).await?;
            Ok(SettingsReport::List {
                rows: list(&cascade)?,
            })
        }
        SettingsAction::Reset { key, field } => {
            let db = common::open_settings_db(config_path).await?;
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

async fn set(db: &SettingsDb, key: &str, patch: &Json) -> anyhow::Result<Json> {
    let row = match classify(key)? {
        RowKey::Component(_) => {
            let stored = stored_row(db, key).await?;
            hylla_config::merge_row(key, stored.as_ref(), patch)?
        }
        RowKey::Model(_) | RowKey::Provider(_) => patch.clone(),
    };
    let row = checked(key, &row)?;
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
