//! Where each value of a retired TOML settings file belongs now.
//!
//! Nothing reads such a file as configuration. A host that finds one still
//! declaring values refuses to start, and this sorts the values by the
//! `settings.db` row that holds each one, so the refusal can name every key and
//! the exact row it moves to.

use std::collections::BTreeMap;

use camino::Utf8Path;
use serde_json::{Map, Value as Json};
use toml::Value as Toml;

use crate::ConfigError;
use crate::components::component;
use crate::rows::{MODEL_ROW_PREFIX, PROVIDER_ROW_PREFIX};

/// The retired desktop settings file's name inside a data directory.
pub const RETIRED_SETTINGS_FILE: &str = "desktop-settings.toml";

/// What `hylla settings import-toml` appends to a file's name once every value
/// it held is in `settings.db`. Nothing reads a file under that name.
pub const IMPORTED_SUFFIX: &str = ".imported";

/// The values one row takes over from the retired file.
#[derive(Debug, Clone, PartialEq)]
pub struct RowMove {
    /// The `settings.db` row key.
    pub row: String,
    /// Each dotted key the file declared for this row, sorted.
    pub keys: Vec<String>,
    /// The row's JSON: one field per key, its value as the file declared it.
    pub value: Json,
}

/// Every value a retired file declares, sorted by where it goes.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct RetiredDeclarations {
    /// One entry per row, in row-key order.
    pub moves: Vec<RowMove>,
    /// Keys no row holds, sorted.
    pub unplaced: Vec<String>,
}

/// Sorts every value `text` declares by the row that now holds it.
///
/// A key belongs to a row when it is `<component>.<field>` for a registered
/// component and one of its fields, or `models.<algo>.<field>` or
/// `providers.<id>.<field>`. The row refuses a wrong type when the command
/// runs, so no type is checked here.
///
/// # Errors
/// [`ConfigError::ParseToml`] naming `path` when `text` is not TOML.
pub fn place_retired_declarations(
    path: &Utf8Path,
    text: &str,
) -> Result<RetiredDeclarations, ConfigError> {
    let table: Toml = toml::from_str(text).map_err(|source| ConfigError::ParseToml {
        path: path.to_owned(),
        source,
    })?;
    let mut leaves = Vec::new();
    flatten(&mut leaves, "", table);

    let mut rows: BTreeMap<String, (Vec<String>, Map<String, Json>)> = BTreeMap::new();
    let mut unplaced = Vec::new();
    for (key, value) in leaves {
        match row_of(&key) {
            Some((row, field)) => {
                let (keys, fields) = rows.entry(row).or_default();
                fields.insert(field, to_json(value));
                keys.push(key);
            }
            None => unplaced.push(key),
        }
    }
    unplaced.sort();
    Ok(RetiredDeclarations {
        moves: rows
            .into_iter()
            .map(|(row, (mut keys, fields))| RowMove {
                row,
                keys: {
                    keys.sort();
                    keys
                },
                value: Json::Object(fields),
            })
            .collect(),
        unplaced,
    })
}

/// The row and field holding `key`. A field name holds no dot, so the row is
/// everything before the last one: `storage.write.x` is `storage.write`'s.
fn row_of(key: &str) -> Option<(String, String)> {
    let (row, field) = key.rsplit_once('.')?;
    if component(row).is_some_and(|c| c.fields.contains(&field)) {
        return Some((row.to_owned(), field.to_owned()));
    }
    [MODEL_ROW_PREFIX, PROVIDER_ROW_PREFIX]
        .into_iter()
        .find_map(|prefix| {
            let (id, field) = key.strip_prefix(prefix)?.split_once('.')?;
            (!id.is_empty() && !field.is_empty() && !field.contains('.'))
                .then(|| (format!("{prefix}{id}"), field.to_owned()))
        })
}

/// Tables become dotted keys; every other value, a list included, is a leaf.
fn flatten(out: &mut Vec<(String, Toml)>, prefix: &str, value: Toml) {
    match value {
        Toml::Table(table) => {
            for (k, v) in table {
                let key = if prefix.is_empty() {
                    k
                } else {
                    format!("{prefix}.{k}")
                };
                flatten(out, &key, v);
            }
        }
        leaf => out.push((prefix.to_owned(), leaf)),
    }
}

fn to_json(value: Toml) -> Json {
    match value {
        Toml::String(s) => Json::String(s),
        Toml::Integer(i) => Json::from(i),
        // JSON has no NaN or infinity. A string keeps the value visible and
        // the row refuses it by name; a null would delete the field.
        Toml::Float(f) => serde_json::Number::from_f64(f)
            .map_or_else(|| Json::String(f.to_string()), Json::Number),
        Toml::Boolean(b) => Json::Bool(b),
        Toml::Datetime(d) => Json::String(d.to_string()),
        Toml::Array(items) => Json::Array(items.into_iter().map(to_json).collect()),
        Toml::Table(table) => {
            Json::Object(table.into_iter().map(|(k, v)| (k, to_json(v))).collect())
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::*;

    fn place(text: &str) -> RetiredDeclarations {
        place_retired_declarations(Utf8Path::new("/d/x.toml"), text).expect(text)
    }

    #[test]
    fn each_value_is_named_under_the_row_that_holds_it() {
        let got = place(
            "log = \"debug\"\n\
             [explorer]\nprotected_paths = [\"~/A\"]\n\
             [storage.write]\nbusy_timeout_ms = 9\n\
             [storage]\ndb_path = \"/c.db\"\n\
             [models.embed_content]\nmodel = \"m\"\nembedding_dim = 8\n\
             [explorer.nested]\nx = 1\n",
        );
        assert_eq!(
            got,
            RetiredDeclarations {
                moves: vec![
                    RowMove {
                        row: "explorer".into(),
                        keys: vec!["explorer.protected_paths".into()],
                        value: json!({"protected_paths": ["~/A"]}),
                    },
                    RowMove {
                        row: "models.embed_content".into(),
                        keys: vec![
                            "models.embed_content.embedding_dim".into(),
                            "models.embed_content.model".into(),
                        ],
                        value: json!({"model": "m", "embedding_dim": 8}),
                    },
                    RowMove {
                        row: "storage".into(),
                        keys: vec!["storage.db_path".into()],
                        value: json!({"db_path": "/c.db"}),
                    },
                    RowMove {
                        row: "storage.write".into(),
                        keys: vec!["storage.write.busy_timeout_ms".into()],
                        value: json!({"busy_timeout_ms": 9}),
                    },
                ],
                unplaced: vec!["explorer.nested.x".into(), "log".into()],
            }
        );
    }

    #[test]
    fn a_field_the_row_lacks_is_not_placed() {
        let got = place("[explorer]\nprotected = []\n[providers.p]\na.b = 1\n");
        assert_eq!(
            (got.moves, got.unplaced),
            (
                vec![],
                vec![
                    "explorer.protected".to_owned(),
                    "providers.p.a.b".to_owned()
                ]
            )
        );
    }

    /// JSON has no NaN or infinity; each stays in the row as the text the file
    /// declared, so the command still carries it and the row refuses it by name.
    #[test]
    fn a_float_json_cannot_hold_is_kept_as_its_text() {
        let got = place("[models.embed_content]\nx = nan\ny = inf\nz = -inf\n");
        assert_eq!(
            got.moves,
            vec![RowMove {
                row: "models.embed_content".into(),
                keys: vec![
                    "models.embed_content.x".into(),
                    "models.embed_content.y".into(),
                    "models.embed_content.z".into(),
                ],
                value: json!({"x": "NaN", "y": "inf", "z": "-inf"}),
            }]
        );
    }

    #[test]
    fn text_that_is_not_toml_is_refused_naming_the_file() {
        let err = place_retired_declarations(Utf8Path::new("/d/x.toml"), "[editor\nfont = ")
            .expect_err("not toml");
        assert!(
            matches!(&err, ConfigError::ParseToml { path, .. } if path == "/d/x.toml"),
            "{err:?}"
        );
    }
}
