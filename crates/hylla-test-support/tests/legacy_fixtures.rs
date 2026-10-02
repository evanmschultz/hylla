//! The committed legacy fixtures are still the files the replaced engine
//! wrote: every database under `fixtures/legacy/`, with the answers that
//! engine gave on them recorded in `baseline.json`.
//!
//! They are what the move to stock SQLite is proven against, and nothing can
//! write them again, because the engine that wrote them is gone. A test that
//! opened a committed file in place would migrate it and so destroy the
//! evidence, silently; this is the check that notices.
//!
//! - `fixtures/legacy/data/` — a whole data directory: `hylla.db` (nodes,
//!   edges, closed windows, FTS, embeddings AND the replaced engine's vector
//!   index), `settings.db`, `audit.db`, `work.db`.
//! - `fixtures/legacy/corpus-exact/hylla.db` — the same corpus, no vector index.
//! - `fixtures/legacy/baseline.json` — the embeddings' source, every stored
//!   vector's digest, the query vectors, and the exact and full-text answers.
//!
//! Every read here is of a scratch copy, and of the table itself: stock SQLite
//! misreads a query the replaced engine's index covers.

use std::path::{Path, PathBuf};

use rusqlite::Connection;
use serde_json::{Value as Json, json};
use sha2::{Digest, Sha256};

/// The width of the model the fixture vectors came from.
const DIM: usize = 1536;
/// Nodes the fixture revised at its second snapshot, each closing one vector
/// window.
const REVISED: i64 = 2;

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("fixtures/legacy")
}

/// Copies a committed fixture directory into a scratch dir, so nothing a test
/// opens can write to a committed file.
fn scratch_copy_of(dir: &Path) -> tempfile::TempDir {
    let scratch = tempfile::tempdir().expect("tempdir");
    for entry in std::fs::read_dir(dir).expect("fixture dir") {
        let entry = entry.expect("entry");
        std::fs::copy(entry.path(), scratch.path().join(entry.file_name())).expect("copy");
    }
    scratch
}

/// Every stored vector, by identity, with the digest of its bytes, in the
/// baseline's shape.
fn stored_vectors(conn: &Connection) -> Json {
    let rows: Vec<Json> = conn
        .prepare(
            "SELECT node_id, facet, version_start, version_end, embedding
               FROM node_embeddings NOT INDEXED ORDER BY node_id, facet, version_start",
        )
        .expect("prepare")
        .query_map((), |row| {
            let blob: Vec<u8> = row.get(4)?;
            Ok(json!({
                "node_id": row.get::<_, String>(0)?,
                "facet": row.get::<_, String>(1)?,
                "version_start": row.get::<_, i64>(2)?,
                "version_end": row.get::<_, Option<i64>>(3)?,
                "bytes": blob.len(),
                "sha256": Sha256::digest(&blob)
                    .iter()
                    .map(|byte| format!("{byte:02x}"))
                    .collect::<String>(),
            }))
        })
        .expect("stored vectors")
        .collect::<Result<_, _>>()
        .expect("rows");
    Json::Array(rows)
}

/// Each committed corpus is unmigrated and holds the recorded vectors, byte
/// for byte: the vector column is still declared in the replaced engine's
/// type, the indexed corpus still carries that engine's index and the other
/// does not, and every vector is a whole one of the model's width.
#[test]
fn the_committed_corpora_are_unmigrated_and_hold_the_recorded_vectors() {
    let baseline: Json = serde_json::from_str(
        &std::fs::read_to_string(fixtures().join("baseline.json")).expect("baseline.json"),
    )
    .expect("baseline JSON");
    for (name, indexed) in [("data", true), ("corpus-exact", false)] {
        let scratch = scratch_copy_of(&fixtures().join(name));
        let conn = Connection::open(scratch.path().join("hylla.db")).expect("raw connection");

        let declared: String = conn
            .query_row(
                "SELECT type FROM pragma_table_info('node_embeddings') WHERE name = 'embedding'",
                (),
                |row| row.get(0),
            )
            .expect("the vector column");
        assert_eq!(declared, format!("F32_BLOB({DIM})"), "{name}");

        let index: i64 = conn
            .query_row(
                "SELECT count(name) FROM sqlite_master
                  WHERE type = 'index' AND name = 'node_embeddings_vec_idx'",
                (),
                |row| row.get(0),
            )
            .expect("schema");
        assert_eq!(index == 1, indexed, "{name}: vector index present");

        let stored = stored_vectors(&conn);
        let recorded = &baseline["corpora"][name]["stored_vectors"];
        assert_eq!(&stored, recorded, "{name}");
        let vectors = stored.as_array().expect("an array");
        assert!(!vectors.is_empty(), "{name}: the corpus holds vectors");
        assert!(
            vectors.iter().all(|vector| vector["bytes"] == DIM * 4),
            "{name}: a stored vector is not {DIM} four-byte components"
        );
        let closed = vectors
            .iter()
            .filter(|vector| !vector["version_end"].is_null())
            .count();
        assert_eq!(
            i64::try_from(closed).expect("fits"),
            REVISED,
            "{name}: every revision closed one vector window"
        );
    }
}
