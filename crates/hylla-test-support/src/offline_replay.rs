//! Typed input validation for offline recorded-fixture replay.
//!
//! Edit boundaries retain their stored values. They do not supply release,
//! Git or ingest-count provenance; a replay caller must declare those axes.

use std::collections::{BTreeMap, BTreeSet};

use serde_json::Value;
use thiserror::Error;

/// A replay plan cannot silently discard an unrecognized cell encoding.
#[derive(Debug, Error)]
pub enum ReplayError {
    #[error("offline replay refused: {0}")]
    Refused(String),
    #[error("offline replay JSON: {0}")]
    Json(#[from] serde_json::Error),
}

/// Raw SQLite values, before any domain conversion or narrowing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Cell {
    Null,
    Integer(i64),
    RealBits(u64),
    Text(Vec<u8>),
    Blob(Vec<u8>),
}

/// One complete exported table. Source rowids stay separate from named cells.
#[derive(Debug)]
pub struct Table {
    pub columns: Vec<String>,
    pub rows: Vec<Vec<Cell>>,
    pub rowid_position: Option<usize>,
}

/// Lossless evidence available to the domain replay planner.
#[derive(Debug)]
pub struct ReplaySource {
    pub tables: BTreeMap<String, Table>,
}

impl ReplaySource {
    /// Decode the export without opening a destination or changing source bytes.
    pub fn decode(bytes: &[u8]) -> Result<Self, ReplayError> {
        let export: Value = serde_json::from_slice(bytes)?;
        if export["format"] != "hylla-offline-lossless-sqlite-v1" {
            return refuse("unsupported export format");
        }
        let mut tables = BTreeMap::new();
        for table in array(&export["tables"])? {
            let name = table["name"].as_str().ok_or_else(|| bad("table name"))?;
            let mut columns = Vec::new();
            let mut names = BTreeSet::new();
            for metadata in array(&table["columns"])? {
                let fields = array(metadata)?;
                let Cell::Text(raw) =
                    decode_cell(fields.get(1).ok_or_else(|| bad("column metadata"))?)?
                else {
                    return refuse("column name is not TEXT");
                };
                let name = String::from_utf8(raw).map_err(|_| bad("non-UTF-8 column name"))?;
                if !names.insert(name.clone()) {
                    return refuse("duplicate column name");
                }
                columns.push(name);
            }
            let rowid_position = if table["rowid"].is_null() {
                None
            } else {
                let position = table["rowid"]["position"]
                    .as_u64()
                    .ok_or_else(|| bad("rowid position"))?;
                let position =
                    usize::try_from(position).map_err(|_| bad("rowid position overflow"))?;
                if position != columns.len() {
                    return refuse("rowid does not follow named columns");
                }
                Some(position)
            };
            let width = columns.len() + usize::from(rowid_position.is_some());
            let mut rows = Vec::new();
            for row in array(&table["rows"])? {
                let cells = array(row)?;
                if cells.len() != width {
                    return refuse("row width differs from table metadata");
                }
                let cells = cells
                    .iter()
                    .map(decode_cell)
                    .collect::<Result<Vec<_>, _>>()?;
                if let Some(position) = rowid_position
                    && !matches!(cells[position], Cell::Integer(_))
                {
                    return refuse("source rowid is not INTEGER");
                }
                rows.push(cells);
            }
            if tables
                .insert(
                    name.to_owned(),
                    Table {
                        columns,
                        rows,
                        rowid_position,
                    },
                )
                .is_some()
            {
                return refuse("duplicate table name");
            }
        }
        Ok(Self { tables })
    }
}

fn decode_cell(value: &Value) -> Result<Cell, ReplayError> {
    let object = value
        .as_object()
        .ok_or_else(|| bad("cell is not an object"))?;
    if object.len() != 1 {
        return refuse("cell must have exactly one type tag");
    }
    let (tag, value) = object.iter().next().ok_or_else(|| bad("empty cell"))?;
    match tag.as_str() {
        "null" if value == true => Ok(Cell::Null),
        "integer" => value
            .as_i64()
            .map(Cell::Integer)
            .ok_or_else(|| bad("invalid INTEGER")),
        "real_bits" => {
            let bits = value.as_str().ok_or_else(|| bad("invalid REAL bits"))?;
            if bits.len() != 16 {
                return refuse("REAL bits must have 16 hex digits");
            }
            let bytes = unhex(bits)?;
            let bytes: [u8; 8] = bytes.try_into().map_err(|_| bad("invalid REAL width"))?;
            Ok(Cell::RealBits(u64::from_be_bytes(bytes)))
        }
        "text_hex" => Ok(Cell::Text(unhex(
            value.as_str().ok_or_else(|| bad("invalid TEXT hex"))?,
        )?)),
        "blob_hex" => Ok(Cell::Blob(unhex(
            value.as_str().ok_or_else(|| bad("invalid BLOB hex"))?,
        )?)),
        _ => refuse("unknown or malformed cell tag"),
    }
}

fn unhex(text: &str) -> Result<Vec<u8>, ReplayError> {
    text.as_bytes()
        .chunks(2)
        .map(|pair| {
            if pair.len() != 2 {
                return refuse("odd hex width");
            }
            let digit = |byte: u8| match byte {
                b'0'..=b'9' => Ok(byte - b'0'),
                b'a'..=b'f' => Ok(byte - b'a' + 10),
                _ => refuse("noncanonical hex digit"),
            };
            Ok((digit(pair[0])? << 4) | digit(pair[1])?)
        })
        .collect()
}

fn array(value: &Value) -> Result<&Vec<Value>, ReplayError> {
    value.as_array().ok_or_else(|| bad("expected array"))
}

fn bad(message: &str) -> ReplayError {
    ReplayError::Refused(message.into())
}
fn refuse<T>(message: &str) -> Result<T, ReplayError> {
    Err(bad(message))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn raw_cells_retain_bytes_and_refuse_ambiguous_encodings() {
        assert_eq!(
            decode_cell(&serde_json::json!({"text_hex":"ff00"})).unwrap(),
            Cell::Text(vec![255, 0])
        );
        assert_eq!(
            decode_cell(&serde_json::json!({"blob_hex":"ff00"})).unwrap(),
            Cell::Blob(vec![255, 0])
        );
        assert_eq!(
            decode_cell(&serde_json::json!({"real_bits":"8000000000000000"})).unwrap(),
            Cell::RealBits((-0.0_f64).to_bits())
        );
        for value in [
            serde_json::json!({"null":false}),
            serde_json::json!({"integer":1,"text_hex":"31"}),
            serde_json::json!({"text_hex":"f"}),
            serde_json::json!({"blob_hex":"FF"}),
            serde_json::json!({"future":true}),
        ] {
            assert!(decode_cell(&value).is_err(), "{value}");
        }
    }
}
