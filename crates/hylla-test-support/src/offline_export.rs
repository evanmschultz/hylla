//! Deterministic, lossless logical export of an owned, offline SQLite fixture copy.
//!
//! This is export evidence, not a production rebuild or a new publication. It does
//! not assign publication UUIDs or times. Callers supply provenance and the planned
//! rebuild date explicitly; this module verifies the source file's SHA-256, not
//! the caller's Git history. Keep the source offline for the entire call.
//!
//! Every table is retained, including unknown, shadow and virtual tables. An
//! unreadable table fails the export. Nothing is classified as disposable data.
//! TEXT and BLOB use distinct tags and hex bytes; REAL uses IEEE-754 bits.
//! UTF-16 databases are refused because SQLite's text API transcodes their bytes.

use std::io::Read;
use std::path::Path;

use rusqlite::{Connection, OpenFlags, types::ValueRef};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};

use crate::data_compare::{COMPARED_PRAGMAS, ROWID_COLUMN};

/// Caller-supplied provenance. No field is inferred from a clock or file mtime.
#[derive(Debug, Clone)]
pub struct ExportInputs {
    /// Committed fixture blob identifier, as recorded by the caller.
    pub source_blob: String,
    /// Commit containing that blob, as recorded by the caller.
    pub source_commit: String,
    /// Expected SHA-256 of the exact standalone SQLite file, lowercase hex.
    pub source_sha256: String,
    /// Explicit planned rebuild date; this does not assert a rebuild occurred.
    pub rebuild_date: String,
}

/// A refused export never returns a partial artifact.
#[derive(Debug, thiserror::Error)]
pub enum ExportError {
    /// Missing or malformed provenance, or unsupported source evidence.
    #[error("offline export refused: {0}")]
    Refused(String),
    /// Source file or companion metadata could not be read.
    #[error("offline export I/O: {0}")]
    Io(#[from] std::io::Error),
    /// SQLite could not read some source evidence.
    #[error("offline export SQLite: {0}")]
    Sqlite(#[from] rusqlite::Error),
    /// Artifact serialization failed.
    #[error("offline export JSON: {0}")]
    Json(#[from] serde_json::Error),
}

/// Export one owned, offline copy without writing it or creating SQLite sidecars.
///
/// Returns canonical JSON bytes suitable for two-export byte comparison. Tables
/// and columns sort by name; rows sort by their complete tagged JSON bytes, with
/// duplicates retained. Original column positions remain in `columns[*].cid`.
/// Schema objects retain their SQL, root page and schema rowid. Table rowids are
/// separate evidence, never confused with a declared column of the same name.
/// All rows are held in memory for deterministic sorting; use on fixture copies,
/// not an unbounded live store. No filesystem destination is opened or replaced.
///
/// # Errors
/// Refuses sidecars, hash mismatch, bad integrity, non-UTF-8 schema names,
/// UTF-16 text storage, inaccessible rowids, and every SQL or file read failure.
/// A caller must prevent concurrent writers; before/after hashes are an extra
/// check, not a substitute for that ownership requirement.
pub fn export_database(path: &Path, inputs: &ExportInputs) -> Result<Vec<u8>, ExportError> {
    validate_inputs(inputs)?;
    let path = path.canonicalize()?;
    if !path.is_file() {
        return Err(ExportError::Refused("source is not a file".into()));
    }
    reject_companions(&path)?;
    verify_hash(&path, &inputs.source_sha256)?;

    // immutable prevents even shared-memory sidecar writes. It is safe only
    // under the owned-offline-source precondition, hence the sidecar refusal.
    let mut uri = String::from("file:");
    for byte in path.as_os_str().as_encoded_bytes() {
        use std::fmt::Write;
        write!(uri, "%{byte:02X}").expect("writing to a String cannot fail");
    }
    uri.push_str("?immutable=1");
    let conn = Connection::open_with_flags(
        uri,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_URI,
    )?;
    conn.execute_batch("PRAGMA query_only=ON; PRAGMA trusted_schema=OFF; BEGIN;")?;
    let encoding: String = conn.query_row("PRAGMA encoding", [], |row| row.get(0))?;
    if encoding != "UTF-8" {
        return Err(ExportError::Refused(format!(
            "{encoding} source would transcode TEXT bytes"
        )));
    }
    let integrity = read_cells(&conn, "PRAGMA integrity_check")?;
    if integrity != vec![vec![json!({"text_hex": hex(b"ok")})]] {
        return Err(ExportError::Refused(format!(
            "integrity_check did not answer only ok: {integrity:?}"
        )));
    }
    let mut pragmas = serde_json::Map::new();
    for name in COMPARED_PRAGMAS {
        pragmas.insert(
            name.into(),
            json!(read_cells(&conn, &format!("PRAGMA {name}"))?),
        );
    }
    let schema = read_cells(
        &conn,
        "SELECT rowid, type, name, tbl_name, rootpage, sql FROM sqlite_schema NOT INDEXED \
         ORDER BY type COLLATE BINARY, name COLLATE BINARY",
    )?;
    let mut table_statement = conn.prepare(
        "SELECT name, type, wr, strict FROM pragma_table_list \
         WHERE schema='main' ORDER BY name COLLATE BINARY",
    )?;
    let table_list = table_statement
        .query_map([], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, i64>(3)?,
            ))
        })?
        .collect::<Result<Vec<_>, _>>()?;
    drop(table_statement);
    let mut tables = Vec::new();
    for (name, kind, without_rowid, strict) in table_list {
        // sqlite_schema itself is included: catalog data is also evidence.
        let mut statement = conn.prepare(
            "SELECT cid, name, type, \"notnull\", dflt_value, pk, hidden \
             FROM pragma_table_xinfo(?1) ORDER BY name COLLATE BINARY",
        )?;
        let columns = statement
            .query_map([&name], |row| {
                Ok((
                    row.get::<_, String>(1)?,
                    (0..7)
                        .map(|i| row.get_ref(i).map(cell))
                        .collect::<Result<Vec<_>, _>>()?,
                ))
            })?
            .collect::<Result<Vec<_>, _>>()?;
        if columns.is_empty() {
            return Err(ExportError::Refused(format!(
                "no columns for table {name:?}"
            )));
        }
        let mut projection = columns
            .iter()
            .map(|(name, _)| quote_ident(name))
            .collect::<Vec<_>>();
        let rowid_alias = if without_rowid == 0 {
            let alias = ["_rowid_", "rowid", "oid"]
                .into_iter()
                .find(|alias| {
                    !columns
                        .iter()
                        .any(|(name, _)| name.eq_ignore_ascii_case(alias))
                })
                .ok_or_else(|| {
                    ExportError::Refused(format!("all rowid aliases shadowed in {name:?}"))
                })?;
            projection.push(quote_ident(alias));
            Some(alias)
        } else {
            None
        };
        let sql = format!(
            "SELECT {} FROM {} NOT INDEXED",
            projection.join(", "),
            quote_ident(&name)
        );
        let mut rows = read_cells(&conn, &sql)?;
        // Sorting encoded cells, rather than SQL values, avoids collation and
        // affinity changing the order of distinct raw values.
        let mut encoded = rows
            .drain(..)
            .map(|row| serde_json::to_vec(&row).map(|bytes| (bytes, row)))
            .collect::<Result<Vec<_>, _>>()?;
        encoded.sort_by(|a, b| a.0.cmp(&b.0));
        let rows = encoded.into_iter().map(|(_, row)| row).collect::<Vec<_>>();
        tables.push(json!({
            "name": name, "kind": kind, "without_rowid": without_rowid,
            "strict": strict,
            "column_metadata_fields": ["cid", "name", "type", "notnull", "default", "pk", "hidden"],
            "columns": columns.into_iter().map(|(_, metadata)| metadata).collect::<Vec<_>>(),
            "rowid": rowid_alias.map(|alias| json!({"label": ROWID_COLUMN, "read_alias": alias, "position": projection.len() - 1})),
            "rows": rows,
        }));
    }
    conn.execute_batch("COMMIT")?;
    drop(conn);
    reject_companions(&path)?;
    verify_hash(&path, &inputs.source_sha256)?;
    Ok(serde_json::to_vec(&json!({
        "format": "hylla-offline-lossless-sqlite-v1",
        "manifest": {
            "source_blob": inputs.source_blob,
            "source_commit": inputs.source_commit,
            "source_sha256": inputs.source_sha256,
            "rebuild_date": inputs.rebuild_date,
            "route": "owned committed fixture copy -> offline lossless export -> planned rebuild",
            "rebuild_status": "not implemented by this route",
            "provenance_validation": "source SHA-256 verified; Git blob and commit are caller assertions",
        },
        "pragmas": pragmas,
        "schema_fields": ["rowid", "type", "name", "table", "rootpage", "sql"],
        "schema": schema,
        "tables": tables,
    }))?)
}

fn validate_inputs(inputs: &ExportInputs) -> Result<(), ExportError> {
    for (name, value) in [
        ("source_blob", inputs.source_blob.as_str()),
        ("source_commit", inputs.source_commit.as_str()),
        ("rebuild_date", inputs.rebuild_date.as_str()),
    ] {
        if value.trim().is_empty() {
            return Err(ExportError::Refused(format!("{name} must be explicit")));
        }
    }
    if inputs.source_sha256.len() != 64
        || !inputs
            .source_sha256
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(ExportError::Refused(
            "source_sha256 must be lowercase SHA-256 hex".into(),
        ));
    }
    Ok(())
}

fn reject_companions(path: &Path) -> Result<(), ExportError> {
    for suffix in ["-wal", "-shm", "-journal"] {
        let mut companion = path.as_os_str().to_os_string();
        companion.push(suffix);
        match std::fs::symlink_metadata(Path::new(&companion)) {
            Ok(_) => {
                return Err(ExportError::Refused(format!(
                    "offline source has {suffix} companion"
                )));
            }
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

fn verify_hash(path: &Path, expected: &str) -> Result<(), ExportError> {
    let mut file = std::fs::File::open(path)?;
    let mut hash = Sha256::new();
    let mut buffer = [0_u8; 65536];
    loop {
        let count = file.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        hash.update(&buffer[..count]);
    }
    let actual = hex(&hash.finalize());
    if actual != expected {
        return Err(ExportError::Refused(format!(
            "source SHA-256 mismatch: expected {expected}, got {actual}"
        )));
    }
    Ok(())
}

fn read_cells(conn: &Connection, sql: &str) -> Result<Vec<Vec<Value>>, rusqlite::Error> {
    let mut statement = conn.prepare(sql)?;
    let width = statement.column_count();
    statement
        .query_map([], |row| {
            (0..width).map(|i| row.get_ref(i).map(cell)).collect()
        })?
        .collect()
}

fn cell(value: ValueRef<'_>) -> Value {
    match value {
        ValueRef::Null => json!({"null": true}),
        ValueRef::Integer(value) => json!({"integer": value}),
        ValueRef::Real(value) => json!({"real_bits": format!("{:016x}", value.to_bits())}),
        ValueRef::Text(bytes) => json!({"text_hex": hex(bytes)}),
        ValueRef::Blob(bytes) => json!({"blob_hex": hex(bytes)}),
    }
}

fn quote_ident(name: &str) -> String {
    format!("\"{}\"", name.replace('"', "\"\""))
}

fn hex(bytes: &[u8]) -> String {
    use std::fmt::Write;
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(out, "{byte:02x}").expect("writing to a String cannot fail");
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inputs(bytes: &[u8]) -> ExportInputs {
        ExportInputs {
            source_blob: "authored synthetic blob assertion".into(),
            source_commit: "authored synthetic commit assertion".into(),
            source_sha256: hex(&Sha256::digest(bytes)),
            rebuild_date: "2026-11-10".into(),
        }
    }

    #[test]
    fn committed_recorded_vectors_export_losslessly_from_an_owned_copy() {
        let source = include_bytes!("../fixtures/data/hylla.db");
        let dir = tempfile::tempdir().expect("owned fixture directory");
        let path = dir.path().join("recorded.db");
        std::fs::write(&path, source).expect("owned source copy");
        let input = ExportInputs {
            source_blob: "0688fae4d9710aab416efbe32517d496abf4f547".into(),
            source_commit: "36da2b867edee266566a670e629b5a5b27cea9f2".into(),
            source_sha256: hex(&Sha256::digest(source)),
            rebuild_date: "2026-11-11".into(),
        };
        let first = export_database(&path, &input).expect("recorded fixture export");
        assert_eq!(
            first,
            export_database(&path, &input).expect("second export")
        );
        assert_eq!(std::fs::read(&path).unwrap(), source);
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        let replay =
            crate::offline_replay::ReplaySource::decode(&first).expect("typed replay source");
        assert_eq!(replay.tables["nodes"].rows.len(), 17);
        assert_eq!(replay.tables["edges"].rows.len(), 18);
        assert_eq!(replay.tables["node_embeddings"].rows.len(), 17);
        let export: Value = serde_json::from_slice(&first).expect("export JSON");
        let tables = export["tables"].as_array().expect("tables");
        let vectors = tables
            .iter()
            .find(|table| table["name"] == "node_embeddings")
            .expect("recorded vectors table");
        assert_eq!(vectors["rows"].as_array().unwrap().len(), 17);
    }

    #[test]
    fn deterministic_raw_cells_unknown_evidence_and_source_untouched() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("synthetic.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch(
            "CREATE TABLE unknown_evidence (z, a, b, c, d, e);
             INSERT INTO unknown_evidence(rowid,z,a,b,c,d,e)
             VALUES (47, NULL, -9223372036854775808, 1.25, CAST(x'ff0061' AS TEXT), x'00ff80', 'a');
             CREATE TABLE vectors (id TEXT PRIMARY KEY, bytes BLOB) WITHOUT ROWID;
             INSERT INTO vectors VALUES ('v', x'0000803f00000080');
             CREATE TABLE generated (x, y GENERATED ALWAYS AS (x+1) STORED);
             INSERT INTO generated(x) VALUES (4);
             CREATE INDEX evidence_index ON unknown_evidence(e);",
        )
        .unwrap();
        drop(conn);
        let before = std::fs::read(&path).unwrap();
        let input = inputs(&before);
        let first = export_database(&path, &input).unwrap();
        assert_eq!(first, export_database(&path, &input).unwrap());
        assert_eq!(before, std::fs::read(&path).unwrap());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 1);
        let artifact: Value = serde_json::from_slice(&first).unwrap();
        let tables = artifact["tables"].as_array().unwrap();
        let unknown = tables
            .iter()
            .find(|t| t["name"] == "unknown_evidence")
            .unwrap();
        // Columns sort a,b,c,d,e,z, with the independent source rowid last.
        assert_eq!(
            unknown["rows"],
            json!([[
                {"integer": i64::MIN}, {"real_bits": "3ff4000000000000"},
                {"text_hex": "ff0061"}, {"blob_hex": "00ff80"},
                {"text_hex": "61"}, {"null": true}, {"integer": 47}
            ]])
        );
        let vectors = tables.iter().find(|t| t["name"] == "vectors").unwrap();
        assert_eq!(
            vectors["rows"],
            json!([[{"blob_hex": "0000803f00000080"}, {"text_hex": "76"}]])
        );
        assert!(vectors["rowid"].is_null());
        let generated = tables.iter().find(|t| t["name"] == "generated").unwrap();
        assert_eq!(
            generated["rows"],
            json!([[{"integer": 4}, {"integer": 5}, {"integer": 1}]])
        );
        assert!(
            artifact["schema"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row[2] == json!({"text_hex": hex(b"evidence_index")}))
        );
        assert_eq!(artifact["manifest"]["source_sha256"], input.source_sha256);
        assert_eq!(artifact["manifest"]["rebuild_date"], input.rebuild_date);
    }

    #[test]
    fn refuses_unrecoverable_rowids_and_transcoded_text() {
        let dir = tempfile::tempdir().unwrap();
        let shadowed = dir.path().join("shadowed.db");
        let conn = Connection::open(&shadowed).unwrap();
        conn.execute_batch(
            "CREATE TABLE evidence(rowid, _rowid_, oid); INSERT INTO evidence VALUES (1, 2, 3)",
        )
        .unwrap();
        drop(conn);
        let bytes = std::fs::read(&shadowed).unwrap();
        assert!(matches!(
            export_database(&shadowed, &inputs(&bytes)),
            Err(ExportError::Refused(_))
        ));
        assert_eq!(bytes, std::fs::read(&shadowed).unwrap());

        let utf16 = dir.path().join("utf16.db");
        let conn = Connection::open(&utf16).unwrap();
        conn.execute_batch("PRAGMA encoding='UTF-16le'; CREATE TABLE evidence(x); INSERT INTO evidence VALUES ('text')").unwrap();
        drop(conn);
        let bytes = std::fs::read(&utf16).unwrap();
        assert!(matches!(
            export_database(&utf16, &inputs(&bytes)),
            Err(ExportError::Refused(_))
        ));
        assert_eq!(bytes, std::fs::read(&utf16).unwrap());
    }

    #[test]
    fn refuses_hash_mismatch_companions_and_malformed_database() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("synthetic.db");
        let conn = Connection::open(&path).unwrap();
        conn.execute_batch("CREATE TABLE evidence(x)").unwrap();
        drop(conn);
        let bytes = std::fs::read(&path).unwrap();
        let mut input = inputs(&bytes);
        input.source_sha256 = "0".repeat(64);
        assert!(matches!(
            export_database(&path, &input),
            Err(ExportError::Refused(_))
        ));
        let input = inputs(&bytes);
        std::fs::write(
            dir.path().join("synthetic.db-wal"),
            b"uncheckpointed evidence",
        )
        .unwrap();
        assert!(matches!(
            export_database(&path, &input),
            Err(ExportError::Refused(_))
        ));
        assert_eq!(bytes, std::fs::read(&path).unwrap());
        let bad = dir.path().join("malformed.db");
        std::fs::write(&bad, b"not a SQLite database").unwrap();
        assert!(export_database(&bad, &inputs(b"not a SQLite database")).is_err());
    }
}
