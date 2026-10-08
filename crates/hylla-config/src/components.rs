//! Host components declared as `settings.db` rows: one row per component, keyed
//! by its dotted name, holding only the fields the operator set.
//!
//! A row is SPARSE: a field it omits falls through to the shipped definition,
//! so a later change to what ships reaches every install that never touched
//! that field. Nothing is copied into a row on read.
//!
//! Each row projects onto the same cascade keypaths a file or env layer
//! declares, so a component's resolver is its validator and nothing here
//! restates a domain rule.

use std::collections::BTreeMap;

use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::Value as Json;

use crate::ConfigError;
use crate::board_channel::{BOARD_CHANNEL_ROW, resolve_board_channel_interval};
use crate::cascade::Cascade;
use crate::ingest_wait::{INGEST_WAIT_ROW, resolve_ingest_wait};
use crate::layers::{ENV_PREFIX, Layer, PinnedLeaf};
use crate::notify::resolve_notify_config;
use crate::pdf_gate::resolve_pdf_gate_caps;
use crate::provenance::Provenance;

/// The `settings.db` row key holding the notification sink.
pub const NOTIFY_ROW: &str = "notify";

/// The notify component's shipped definition, as a row. Locked equal to
/// [`crate::NOTIFY_DEFAULTS_TOML`] by test, since the cascade folds that in.
pub const NOTIFY_SHIPPED_JSON: &str = r#"{"enabled":false}"#;

/// Who a component belongs to. Data for the owner/children model; only the
/// host owns components today.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ComponentOwner {
    /// The Hylla host process itself.
    Host,
}

/// One registered component: its row key, fields, shipped definition and the
/// resolver that validates it.
#[derive(Debug)]
pub struct Component {
    /// Row key and cascade prefix.
    pub key: &'static str,
    /// Every field a row may hold.
    pub fields: &'static [&'static str],
    /// The shipped definition as JSON; `None` when nothing ships.
    pub shipped: Option<&'static str>,
    /// Who owns the component.
    pub owner: ComponentOwner,
    /// Components nested under this one.
    pub children: &'static [&'static str],
    canonical: fn(&str, &Json) -> Result<Json, ConfigError>,
    project: fn(&str, &Json) -> Result<Leaves, ConfigError>,
    validate: fn(&Cascade) -> Result<(), ConfigError>,
}

/// Env-spelling leaves one row projects into.
type Leaves = Vec<(String, PinnedLeaf)>;

impl Component {
    /// The row, parsed and re-serialized so it holds only the set fields.
    ///
    /// # Errors
    /// [`ConfigError::InvalidSettingsRow`] for an unknown field or a wrong type.
    pub fn canonical(&self, value: &Json) -> Result<Json, ConfigError> {
        (self.canonical)(self.key, value)
    }

    /// The row as typed env-spelling leaves for [`Layer::from_settings_rows`].
    ///
    /// # Errors
    /// As [`Self::canonical`].
    pub fn project(&self, value: &Json) -> Result<Vec<(String, PinnedLeaf)>, ConfigError> {
        (self.project)(self.key, value)
    }

    /// Runs the component's resolver over `cascade`.
    ///
    /// # Errors
    /// Whatever the resolver refuses, naming the key.
    pub fn validate(&self, cascade: &Cascade) -> Result<(), ConfigError> {
        (self.validate)(cascade)
    }

    /// The dotted cascade key of one field.
    pub fn keypath(&self, field: &str) -> String {
        format!("{}.{field}", self.key)
    }
}

/// The notification sink row. Types match what [`resolve_notify_config`] reads.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NotifyRow {
    /// Turns the sink on.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub enabled: Option<bool>,
    /// Wire format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    /// Where the alert is POSTed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub url: Option<String>,
    /// NAME of the env var holding a bearer token; never the token.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub token_env_var: Option<String>,
    /// Whole-request bound; `i64` so `<= 0` is a keyed refusal.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<i64>,
    /// Connect bound, same contract.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub connect_timeout_ms: Option<i64>,
    /// The APNs topic: the phone app's bundle id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apns_topic: Option<String>,
    /// NAME of the env var holding the Apple team id; never the id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apns_team_id_env_var: Option<String>,
    /// NAME of the env var holding the APNs key id; never the id.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apns_key_id_env_var: Option<String>,
    /// NAME of the env var holding the `.p8` key's path; never the key.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub apns_key_path_env_var: Option<String>,
}

/// The board-channel cadence row.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BoardChannelRow {
    /// Time between two `work.db` checks.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub poll_interval_ms: Option<i64>,
}

const NOTIFY: Component = Component {
    key: NOTIFY_ROW,
    fields: &[
        "enabled",
        "kind",
        "url",
        "token_env_var",
        "timeout_ms",
        "connect_timeout_ms",
        "apns_topic",
        "apns_team_id_env_var",
        "apns_key_id_env_var",
        "apns_key_path_env_var",
    ],
    shipped: Some(NOTIFY_SHIPPED_JSON),
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<NotifyRow>,
    project: project_notify,
    validate: |cascade| resolve_notify_config(cascade).map(drop),
};

const BOARD_CHANNEL: Component = Component {
    key: BOARD_CHANNEL_ROW,
    fields: &["poll_interval_ms"],
    shipped: None,
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<BoardChannelRow>,
    project: project_board_channel,
    validate: |cascade| resolve_board_channel_interval(cascade).map(drop),
};

/// The `settings.db` row key holding the PDF gate caps.
pub const PDF_GATE_ROW: &str = "doc.pdf_gate";

/// The PDF gate caps' shipped definition, as a row. Locked equal to
/// [`crate::PDF_GATE_DEFAULTS_TOML`] by test, since the cascade folds that in.
pub const PDF_GATE_SHIPPED_JSON: &str = r#"{"max_file_bytes":268435456,"max_object_count":1000000,"max_nesting_depth":32,"max_decompression_ratio":100,"max_total_decompressed":1073741824,"max_pages":10000}"#;

/// The PDF gate caps row. `i64` so a zero or negative value reaches
/// [`resolve_pdf_gate_caps`] and is refused there by name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PdfGateRow {
    /// Raw file size, bytes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_file_bytes: Option<i64>,
    /// Indirect-object count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_object_count: Option<i64>,
    /// Array/dictionary nesting depth.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_nesting_depth: Option<i64>,
    /// Per-stream expansion ratio.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_decompression_ratio: Option<i64>,
    /// Running decompressed-byte budget.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_total_decompressed: Option<i64>,
    /// Page count.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_pages: Option<i64>,
}

const PDF_GATE: Component = Component {
    key: PDF_GATE_ROW,
    fields: &[
        "max_file_bytes",
        "max_object_count",
        "max_nesting_depth",
        "max_decompression_ratio",
        "max_total_decompressed",
        "max_pages",
    ],
    shipped: Some(PDF_GATE_SHIPPED_JSON),
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<PdfGateRow>,
    project: project_pdf_gate,
    validate: |cascade| resolve_pdf_gate_caps(cascade).map(drop),
};

/// The ingest wait's shipped definition, as a row. Locked equal to
/// [`crate::INGEST_WAIT_DEFAULTS_TOML`] by test, since the cascade folds that in.
pub const INGEST_WAIT_SHIPPED_JSON: &str = r#"{"timeout_ms":1800000}"#;

/// The ingest wait row. `i64` so a zero or negative value reaches
/// [`resolve_ingest_wait`] and is refused there by name.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct IngestWaitRow {
    /// How long the app waits for one ingest to answer, ms.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub timeout_ms: Option<i64>,
}

const INGEST_WAIT: Component = Component {
    key: INGEST_WAIT_ROW,
    fields: &["timeout_ms"],
    shipped: Some(INGEST_WAIT_SHIPPED_JSON),
    owner: ComponentOwner::Host,
    children: &[],
    canonical: canonical::<IngestWaitRow>,
    project: project_ingest_wait,
    validate: |cascade| resolve_ingest_wait(cascade).map(drop),
};

/// Every registered component.
pub const COMPONENTS: &[Component] = &[NOTIFY, BOARD_CHANNEL, PDF_GATE, INGEST_WAIT];

/// The component stored under `key`, if one is registered.
pub fn component(key: &str) -> Option<&'static Component> {
    COMPONENTS.iter().find(|c| c.key == key)
}

fn parse<T: DeserializeOwned>(key: &str, value: &Json) -> Result<T, ConfigError> {
    serde_json::from_value(value.clone()).map_err(|err| ConfigError::InvalidSettingsRow {
        key: key.to_owned(),
        detail: err.to_string(),
    })
}

fn canonical<T: DeserializeOwned + Serialize>(
    key: &str,
    value: &Json,
) -> Result<Json, ConfigError> {
    let row: T = parse(key, value)?;
    serde_json::to_value(&row).map_err(|err| ConfigError::InvalidSettingsRow {
        key: key.to_owned(),
        detail: err.to_string(),
    })
}

fn env_name(key: &str, field: &str) -> String {
    format!(
        "{ENV_PREFIX}{}__{}",
        key.replace('.', "__").to_ascii_uppercase(),
        field.to_ascii_uppercase()
    )
}

/// Strings are pinned so a numeric-looking topic or name is never coerced.
fn project_notify(key: &str, value: &Json) -> Result<Vec<(String, PinnedLeaf)>, ConfigError> {
    let row: NotifyRow = parse(key, value)?;
    let name = |field| env_name(key, field);
    let mut out = Vec::new();
    if let Some(v) = row.enabled {
        out.push((name("enabled"), PinnedLeaf::Inferred(v.to_string())));
    }
    for (field, v) in [
        ("kind", row.kind),
        ("url", row.url),
        ("token_env_var", row.token_env_var),
        ("apns_topic", row.apns_topic),
        ("apns_team_id_env_var", row.apns_team_id_env_var),
        ("apns_key_id_env_var", row.apns_key_id_env_var),
        ("apns_key_path_env_var", row.apns_key_path_env_var),
    ] {
        if let Some(v) = v {
            out.push((name(field), PinnedLeaf::Str(v)));
        }
    }
    for (field, v) in [
        ("timeout_ms", row.timeout_ms),
        ("connect_timeout_ms", row.connect_timeout_ms),
    ] {
        if let Some(v) = v {
            out.push((name(field), PinnedLeaf::Inferred(v.to_string())));
        }
    }
    Ok(out)
}

fn project_board_channel(
    key: &str,
    value: &Json,
) -> Result<Vec<(String, PinnedLeaf)>, ConfigError> {
    let row: BoardChannelRow = parse(key, value)?;
    Ok(row
        .poll_interval_ms
        .map(|v| {
            (
                env_name(key, "poll_interval_ms"),
                PinnedLeaf::Inferred(v.to_string()),
            )
        })
        .into_iter()
        .collect())
}

fn project_pdf_gate(key: &str, value: &Json) -> Result<Vec<(String, PinnedLeaf)>, ConfigError> {
    let row: PdfGateRow = parse(key, value)?;
    Ok([
        ("max_file_bytes", row.max_file_bytes),
        ("max_object_count", row.max_object_count),
        ("max_nesting_depth", row.max_nesting_depth),
        ("max_decompression_ratio", row.max_decompression_ratio),
        ("max_total_decompressed", row.max_total_decompressed),
        ("max_pages", row.max_pages),
    ]
    .into_iter()
    .filter_map(|(field, v)| v.map(|v| (env_name(key, field), PinnedLeaf::Inferred(v.to_string()))))
    .collect())
}

fn project_ingest_wait(key: &str, value: &Json) -> Result<Vec<(String, PinnedLeaf)>, ConfigError> {
    let row: IngestWaitRow = parse(key, value)?;
    Ok(row
        .timeout_ms
        .map(|v| {
            (
                env_name(key, "timeout_ms"),
                PinnedLeaf::Inferred(v.to_string()),
            )
        })
        .into_iter()
        .collect())
}

/// The layer every registered component row projects into, provenance
/// `Settings(<row key>)`. Rows under unregistered keys are not components and
/// are skipped.
///
/// # Errors
/// [`ConfigError::InvalidSettingsRow`] naming the first malformed row.
pub fn component_layer<I>(rows: I) -> Result<Layer, ConfigError>
where
    I: IntoIterator<Item = (String, Json)>,
{
    let mut projected = Vec::new();
    for (key, value) in rows {
        if let Some(component) = component(&key) {
            projected.push((key, component.project(&value)?));
        }
    }
    Ok(Layer::from_settings_rows(projected.into_iter()))
}

/// Applies `patch` over `stored` field by field; a `null` removes the field.
///
/// # Errors
/// [`ConfigError::InvalidSettingsRow`] when either side is not a JSON object.
pub fn merge_row(key: &str, stored: Option<&Json>, patch: &Json) -> Result<Json, ConfigError> {
    let not_object = || ConfigError::InvalidSettingsRow {
        key: key.to_owned(),
        detail: "expected a JSON object".to_owned(),
    };
    let mut merged = match stored {
        Some(Json::Object(map)) => map.clone(),
        Some(_) => return Err(not_object()),
        None => serde_json::Map::new(),
    };
    let Json::Object(patch) = patch else {
        return Err(not_object());
    };
    for (field, value) in patch {
        if value.is_null() {
            merged.remove(field);
        } else {
            merged.insert(field.clone(), value.clone());
        }
    }
    Ok(Json::Object(merged))
}

/// One cascade key as resolved: value and the layer that set it, or neither.
#[derive(Debug, Clone, PartialEq)]
pub struct ResolvedField {
    /// Dotted cascade key.
    pub key: String,
    /// Resolved value; `None` when no layer declares it.
    pub value: Option<Json>,
    /// Layer that set it; `None` when no layer declares it.
    pub provenance: Option<Provenance>,
}

/// Resolves each of `keys` through `cascade`, keeping provenance.
///
/// # Errors
/// [`ConfigError::InvalidSettingsRow`] when a value cannot be rendered as JSON.
pub fn resolve_keys<I>(cascade: &Cascade, keys: I) -> Result<Vec<ResolvedField>, ConfigError>
where
    I: IntoIterator<Item = String>,
{
    let mut out = Vec::new();
    for key in keys {
        let (value, provenance) = match cascade.resolve_raw(&key) {
            Ok(raw) => (
                Some(serde_json::to_value(&raw.value).map_err(|err| {
                    ConfigError::InvalidSettingsRow {
                        key: key.clone(),
                        detail: err.to_string(),
                    }
                })?),
                Some(raw.provenance),
            ),
            Err(ConfigError::MissingKey(_)) => (None, None),
            Err(err) => return Err(err),
        };
        out.push(ResolvedField {
            key,
            value,
            provenance,
        });
    }
    Ok(out)
}

/// Each registered component's fields, resolved.
///
/// # Errors
/// As [`resolve_keys`].
pub fn resolve_components(
    cascade: &Cascade,
) -> Result<BTreeMap<&'static str, Vec<ResolvedField>>, ConfigError> {
    COMPONENTS
        .iter()
        .map(|c| {
            resolve_keys(cascade, c.fields.iter().map(|f| c.keypath(f)))
                .map(|fields| (c.key, fields))
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::board_channel::BOARD_CHANNEL_POLL_INTERVAL_MS_KEY;
    use crate::notify::{
        NOTIFY_DEFAULTS_TOML, NOTIFY_TIMEOUT_MS_KEY, NOTIFY_URL_KEY, NotifyConfig,
    };
    use serde_json::json;

    fn shipped() -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(NOTIFY_DEFAULTS_TOML).expect("shipped"));
        c
    }

    fn over_rows(rows: &[(&str, Json)]) -> Cascade {
        let mut c = shipped();
        c.push(
            component_layer(rows.iter().map(|(k, v)| ((*k).to_owned(), v.clone())))
                .expect("rows project"),
        );
        c
    }

    fn full_notify() -> Json {
        json!({"enabled": true, "kind": "ntfy,apns", "url": "https://ntfy.example/123",
               "token_env_var": "NTFY_TOKEN", "timeout_ms": 5000, "connect_timeout_ms": 3000,
               "apns_topic": "io.hylla.mobile", "apns_team_id_env_var": "APPLE_DEVELOPMENT_TEAM",
               "apns_key_id_env_var": "APNS_KEY_ID", "apns_key_path_env_var": "APNS_KEY_PATH"})
    }

    #[test]
    fn the_shipped_json_matches_the_shipped_toml() {
        let from_toml = resolve_components(&shipped()).unwrap();
        let mut from_json = Cascade::new();
        from_json.push(
            component_layer([(
                NOTIFY_ROW.to_owned(),
                serde_json::from_str(NOTIFY_SHIPPED_JSON).unwrap(),
            )])
            .unwrap(),
        );
        let from_json = resolve_components(&from_json).unwrap();
        let values = |m: &BTreeMap<&str, Vec<ResolvedField>>| {
            m[NOTIFY_ROW]
                .iter()
                .map(|f| f.value.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(values(&from_toml), values(&from_json));
    }

    #[test]
    fn a_row_projects_every_field_with_its_row_as_provenance() {
        let c = over_rows(&[(NOTIFY_ROW, full_notify())]);
        let NotifyConfig::Enabled(sink) = resolve_notify_config(&c).unwrap() else {
            panic!("the row enabled it");
        };
        let ntfy = sink.ntfy.expect("the row declared ntfy");
        let apns = sink.apns.expect("the row declared apns");
        assert_eq!(sink.timeout_ms.value.get(), 5000);
        assert_eq!(sink.connect_timeout_ms.value.get(), 3000);
        assert_eq!(ntfy.url.provenance, Provenance::Settings(NOTIFY_ROW.into()));
        assert_eq!(
            ntfy.token_env_var.map(|t| t.value.as_str().to_owned()),
            Some("NTFY_TOKEN".to_owned())
        );
        assert_eq!(
            (
                apns.topic.value.as_str(),
                apns.team_id_env_var.value.as_str(),
                apns.key_id_env_var.value.as_str(),
                apns.key_path_env_var.value.as_str(),
                apns.topic.provenance,
            ),
            (
                "io.hylla.mobile",
                "APPLE_DEVELOPMENT_TEAM",
                "APNS_KEY_ID",
                "APNS_KEY_PATH",
                Provenance::Settings(NOTIFY_ROW.into())
            )
        );
    }

    #[test]
    fn a_numeric_looking_string_stays_a_string() {
        let c = over_rows(&[(NOTIFY_ROW, json!({"kind": "123", "url": "456"}))]);
        assert_eq!(
            c.resolve::<String>("notify.kind").unwrap().value,
            "123".to_owned()
        );
        assert_eq!(c.resolve::<String>(NOTIFY_URL_KEY).unwrap().value, "456");
    }

    #[test]
    fn a_sparse_row_leaves_the_shipped_fields_shipped() {
        let c = over_rows(&[(NOTIFY_ROW, json!({"timeout_ms": 10}))]);
        let got = resolve_components(&c).unwrap();
        let field = |k: &str| got[NOTIFY_ROW].iter().find(|f| f.key == k).unwrap().clone();
        assert_eq!(
            field("notify.enabled").provenance,
            Some(Provenance::Default)
        );
        assert_eq!(
            field(NOTIFY_TIMEOUT_MS_KEY).provenance,
            Some(Provenance::Settings(NOTIFY_ROW.into()))
        );
        assert_eq!(field(NOTIFY_URL_KEY).value, None);
    }

    #[test]
    fn a_board_channel_row_declares_the_interval() {
        let c = over_rows(&[(BOARD_CHANNEL_ROW, json!({"poll_interval_ms": 2000}))]);
        assert_eq!(
            resolve_board_channel_interval(&c).unwrap(),
            std::time::Duration::from_secs(2)
        );
        let resolved = c
            .resolve::<i64>(BOARD_CHANNEL_POLL_INTERVAL_MS_KEY)
            .unwrap();
        assert_eq!(
            resolved.provenance,
            Provenance::Settings(BOARD_CHANNEL_ROW.into())
        );
    }

    #[test]
    fn unknown_fields_and_wrong_types_are_refused_naming_the_row() {
        for (key, bad) in [
            (NOTIFY_ROW, json!({"urll": "x"})),
            (NOTIFY_ROW, json!({"timeout_ms": "5000"})),
            (BOARD_CHANNEL_ROW, json!({"enabled": true})),
            (BOARD_CHANNEL_ROW, json!({"author": "orchestrator"})),
        ] {
            let err = component_layer([(key.to_owned(), bad.clone())]).unwrap_err();
            assert!(
                matches!(&err, ConfigError::InvalidSettingsRow { key: k, .. } if k == key),
                "{bad}: {err:?}"
            );
        }
    }

    #[test]
    fn unregistered_rows_are_not_components() {
        let layer = component_layer([("models.embed_content".to_owned(), json!({"x": 1}))])
            .expect("skipped");
        assert_eq!(layer.keys().count(), 0);
    }

    #[test]
    fn validation_is_the_resolver() {
        let mut row = full_notify();
        row["timeout_ms"] = json!(0);
        let err = component(NOTIFY_ROW)
            .unwrap()
            .validate(&over_rows(&[(NOTIFY_ROW, row)]))
            .unwrap_err();
        assert!(
            matches!(&err, ConfigError::InvalidCap { key, .. } if key == NOTIFY_TIMEOUT_MS_KEY),
            "{err:?}"
        );
        let err = component(BOARD_CHANNEL_ROW)
            .unwrap()
            .validate(&shipped())
            .unwrap_err();
        assert!(matches!(err, ConfigError::MissingKey(_)), "{err:?}");
    }

    #[test]
    fn merge_overlays_and_null_removes() {
        let merged = merge_row(
            NOTIFY_ROW,
            Some(&json!({"enabled": true, "url": "a"})),
            &json!({"url": "b", "enabled": null, "kind": "ntfy"}),
        )
        .unwrap();
        assert_eq!(merged, json!({"url": "b", "kind": "ntfy"}));
        assert!(merge_row(NOTIFY_ROW, None, &json!([1])).is_err());
    }

    #[test]
    fn canonical_keeps_only_the_set_fields() {
        let c = component(NOTIFY_ROW)
            .unwrap()
            .canonical(&json!({"timeout_ms": 5}))
            .unwrap();
        assert_eq!(c, json!({"timeout_ms": 5}));
    }

    fn pdf_gate_shipped() -> Cascade {
        let mut c = Cascade::new();
        c.push(Layer::defaults(crate::PDF_GATE_DEFAULTS_TOML).expect("shipped"));
        c
    }

    #[test]
    fn the_pdf_gate_shipped_json_matches_the_shipped_toml() {
        let mut from_json = Cascade::new();
        from_json.push(
            component_layer([(
                PDF_GATE_ROW.to_owned(),
                serde_json::from_str(PDF_GATE_SHIPPED_JSON).unwrap(),
            )])
            .unwrap(),
        );
        let values = |c: &Cascade| {
            resolve_components(c).unwrap()[PDF_GATE_ROW]
                .iter()
                .map(|f| f.value.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(values(&pdf_gate_shipped()), values(&from_json));
    }

    #[test]
    fn a_pdf_gate_row_overrides_one_cap_and_names_itself() {
        let mut c = pdf_gate_shipped();
        c.push(component_layer([(PDF_GATE_ROW.to_owned(), json!({"max_pages": 3}))]).unwrap());
        let caps = resolve_pdf_gate_caps(&c).unwrap();
        assert_eq!(caps.max_pages.value, 3);
        assert_eq!(
            caps.max_pages.provenance,
            Provenance::Settings(PDF_GATE_ROW.into())
        );
        assert_eq!(caps.max_file_bytes.provenance, Provenance::Default);
    }

    #[test]
    fn a_zero_pdf_gate_row_is_refused_by_the_resolver() {
        let mut c = pdf_gate_shipped();
        c.push(component_layer([(PDF_GATE_ROW.to_owned(), json!({"max_pages": 0}))]).unwrap());
        let err = component(PDF_GATE_ROW).unwrap().validate(&c).unwrap_err();
        assert!(
            matches!(&err, ConfigError::InvalidCap { key, value: 0 } if key == "doc.pdf_gate.max_pages"),
            "{err:?}"
        );
        let err = component_layer([(PDF_GATE_ROW.to_owned(), json!({"max_page": 3}))]).unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidSettingsRow { .. }),
            "{err:?}"
        );
    }

    #[test]
    fn the_ingest_wait_shipped_json_matches_the_shipped_toml() {
        let mut from_toml = Cascade::new();
        from_toml.push(Layer::defaults(crate::INGEST_WAIT_DEFAULTS_TOML).expect("shipped"));
        let mut from_json = Cascade::new();
        from_json.push(
            component_layer([(
                INGEST_WAIT_ROW.to_owned(),
                serde_json::from_str(INGEST_WAIT_SHIPPED_JSON).unwrap(),
            )])
            .unwrap(),
        );
        assert_eq!(
            resolve_ingest_wait(&from_toml).unwrap().value,
            resolve_ingest_wait(&from_json).unwrap().value
        );
    }

    #[test]
    fn an_ingest_wait_row_overrides_the_shipped_wait_and_names_itself() {
        let mut c = Cascade::new();
        c.push(Layer::defaults(crate::INGEST_WAIT_DEFAULTS_TOML).expect("shipped"));
        c.push(
            component_layer([(INGEST_WAIT_ROW.to_owned(), json!({"timeout_ms": 2000}))]).unwrap(),
        );
        let got = resolve_ingest_wait(&c).unwrap();
        assert_eq!(got.value.get(), 2000);
        assert_eq!(got.provenance, Provenance::Settings(INGEST_WAIT_ROW.into()));
        let err = component(INGEST_WAIT_ROW)
            .unwrap()
            .validate(&{
                let mut z = Cascade::new();
                z.push(
                    component_layer([(INGEST_WAIT_ROW.to_owned(), json!({"timeout_ms": 0}))])
                        .unwrap(),
                );
                z
            })
            .unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidCap { value: 0, .. }),
            "{err:?}"
        );
        let err = component_layer([(INGEST_WAIT_ROW.to_owned(), json!({"wait": 1}))]).unwrap_err();
        assert!(
            matches!(err, ConfigError::InvalidSettingsRow { .. }),
            "{err:?}"
        );
    }

    #[test]
    fn every_component_is_host_owned_and_childless() {
        for c in COMPONENTS {
            assert_eq!(c.owner, ComponentOwner::Host);
            assert!(c.children.is_empty());
        }
    }
}
