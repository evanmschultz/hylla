//! `hylla ingest --mode embeddings` over a TOML file, a stylesheet and a shell
//! script, under the shipped per-language declaration seeded into settings.db:
//! every byte of each file sits under exactly one content vector.
//!
//! Two failures this guards, read off the corpus rows:
//! - the same bytes embedded twice, once by the file and again by a table,
//!   rule set or shell function inside it;
//! - bytes embedded by nothing: a top-level key, an array-of-tables, an
//!   `@media` block, a comment or a script's top-level commands, which no
//!   inner unit holds.

use hylla_test_support::rows::open_sql;
use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::process::Command;

const TOML: &str = "# Service settings.\nname = \"demo\"\nversion = 3\n\n[server]\nhost = \"localhost\"\nport = 8080\n\n[[plugins]]\nname = \"alpha\"\n\n[[plugins]]\nname = \"beta\"\n";

const CSS: &str = "/* Layout for the demo page. */\n@import url(\"base.css\");\n\nbody {\n  margin: 0;\n}\n\n@media (max-width: 600px) {\n  .card { padding: 4px; }\n}\n\n.title { font-weight: bold; }\n";

const SH: &str = "#!/usr/bin/env bash\n# Greets the root it is given.\nset -euo pipefail\nROOT=\"${1:-.}\"\n\ngreet() {\n  echo \"hello $1\"\n}\n\ncase \"$ROOT\" in\n  /*) echo absolute ;;\n  *) echo relative ;;\nesac\ngreet \"$ROOT\"\n";

/// Each file, and the inner kind whose presence makes the double-embedding
/// question real for it: without one, a pass here would be vacuous.
const FILES: [(&str, &str, &str); 3] = [
    ("config.toml", TOML, "code.table"),
    ("style.css", CSS, "code.rule_set"),
    ("run.sh", SH, "code.function_definition"),
];

fn ingest(data_dir: &Path, repo: &Path, embed_base_url: &str, artifact: &str) {
    let dim = hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM.to_string();
    let cap = hylla_test_support::fixtures::FIXTURE_MAX_INPUT_TOKENS.to_string();
    let out = Command::new(env!("CARGO_BIN_EXE_hylla"))
        .current_dir(repo)
        .env("HOME", data_dir.with_file_name("home"))
        .env("HYLLA_DATA_DIR", data_dir)
        .env(
            "HYLLA_MODELS__EMBED_CONTENT__MODEL",
            "fixture/text-embedding-fixture",
        )
        .env("HYLLA_MODELS__EMBED_CONTENT__EMBEDDING_DIM", &dim)
        .env("HYLLA_MODELS__EMBED_CONTENT__MAX_INPUT_TOKENS", &cap)
        .env("HYLLA_MODELS__EMBED_CONTENT__MARGIN", "0")
        .env("HYLLA_MODELS__EMBED_CONTENT__TOKENIZER", "cl100k_base")
        .env("HYLLA_MODELS__EMBED_CONTENT__FALLBACK_POLICY", "split")
        .env("HYLLA_PROVIDERS__FIXTURE__BASE_URL", embed_base_url)
        .env("HYLLA_PROVIDERS__FIXTURE__AUTH_MODE", "none")
        .env("HYLLA_PROVIDERS__FIXTURE__TIMEOUT_MS", "30000")
        .env("HYLLA_PROVIDERS__FIXTURE__CONNECT_TIMEOUT_MS", "5000")
        .args([
            "--json",
            "ingest",
            "repo",
            repo.to_str().expect("utf8 repo"),
            "--mode",
            "embeddings",
            "--artifact-id",
            artifact,
            "--branch",
            "main",
            "--type",
            "code",
            "--prompt-profile",
            "default",
        ])
        .output()
        .expect("spawn hylla");
    assert!(
        out.status.success(),
        "`hylla ingest` failed: stdout={} stderr={}",
        String::from_utf8_lossy(&out.stdout),
        String::from_utf8_lossy(&out.stderr)
    );
}

/// A Rust crate ingested beside the three files: a free function and a method,
/// the function-level units that must keep their own content vectors.
const RUST: &str = "/// Adds one to a number.\npub fn bump(n: i32) -> i32 {\n    n + 1\n}\n\npub struct Counter {\n    pub value: i32,\n}\n\nimpl Counter {\n    pub fn next(&self) -> i32 {\n        bump(self.value)\n    }\n}\n";

fn echo_server() -> String {
    format!(
        "{}/v1",
        hylla_test_support::fixture_server::spawn_echo_embeddings_server(
            hylla_test_support::fixtures::FIXTURE_EMBEDDING_DIM
        )
    )
}

/// One open node of a file: its kind, its byte range, and whether it holds an
/// open content vector.
struct Placed {
    id: String,
    kind: String,
    start: usize,
    end: usize,
    embedded: bool,
}

/// Every open, located node of `artifact`, grouped by file.
fn placed_by_file(conn: &rusqlite::Connection, artifact: &str) -> BTreeMap<String, Vec<Placed>> {
    let vectors: BTreeSet<String> = conn
        .prepare(&format!(
            "SELECT node_id FROM node_embeddings \
             WHERE artifact_id = ?1 AND {open} AND facet = 'content'",
            open = open_sql("")
        ))
        .expect("prepare embeddings")
        .query_map([artifact], |row| row.get(0))
        .expect("embeddings")
        .collect::<Result<_, _>>()
        .expect("row");
    let rows: Vec<(String, String, String, i64, i64)> = conn
        .prepare(&format!(
            "SELECT node_id, kind, file_path, json_extract(locator_json, '$.start_byte'), \
               json_extract(locator_json, '$.end_byte') \
             FROM nodes WHERE artifact_id = ?1 AND {open} \
               AND locator_json IS NOT NULL",
            open = open_sql("")
        ))
        .expect("prepare nodes")
        .query_map([artifact], |row| {
            Ok((
                row.get(0)?,
                row.get(1)?,
                row.get(2)?,
                row.get(3)?,
                row.get(4)?,
            ))
        })
        .expect("nodes")
        .collect::<Result<_, _>>()
        .expect("row");
    let mut out: BTreeMap<String, Vec<Placed>> = BTreeMap::new();
    for (id, kind, file, start, end) in rows {
        let embedded = vectors.contains(&id);
        out.entry(file).or_default().push(Placed {
            id,
            kind,
            start: usize::try_from(start).expect("start fits"),
            end: usize::try_from(end).expect("end fits"),
            embedded,
        });
    }
    out
}

/// Ingests the three files and returns, per file, how many content vectors
/// hold each of its bytes, plus the vector-holding nodes over each byte.
fn ingest_and_count(tag: &str) -> BTreeMap<&'static str, Vec<Vec<String>>> {
    let root = tempfile::tempdir().expect("tempdir");
    let data_dir = root.path().join("state");
    let repo = root.path().join("repo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    for (name, text, _) in FILES {
        std::fs::write(repo.join(name), text).expect("write fixture");
    }
    let artifact = format!("github.com/hylla-io/config-units-{tag}");
    ingest(&data_dir, &repo, &echo_server(), &artifact);
    let conn = rusqlite::Connection::open(data_dir.join("hylla.db")).expect("open corpus");
    let placed = placed_by_file(&conn, &artifact);

    let mut out = BTreeMap::new();
    for (name, text, inner_kind) in FILES {
        let nodes = placed
            .get(name)
            .unwrap_or_else(|| panic!("ingest built no node for {name}"));
        assert!(
            nodes.iter().any(|n| n.kind == inner_kind),
            "precondition: {name} must hold a {inner_kind}, or nothing inside it could share \
             its bytes; kinds = {:?}",
            nodes
                .iter()
                .map(|n| n.kind.as_str())
                .collect::<BTreeSet<_>>()
        );
        let mut holders: Vec<Vec<String>> = vec![Vec::new(); text.len()];
        for node in nodes.iter().filter(|n| n.embedded) {
            assert!(
                node.end <= text.len() && node.start <= node.end,
                "{} spans {}..{} outside {name}'s {} bytes",
                node.id,
                node.start,
                node.end,
                text.len()
            );
            for held in &mut holders[node.start..node.end] {
                held.push(format!("{} ({})", node.id, node.kind));
            }
        }
        out.insert(name, holders);
    }
    out
}

/// The first byte of `text` whose holder count `wrong` rejects, with what holds
/// it, so a failure names the bytes and the nodes.
fn first_offence(
    text: &str,
    holders: &[Vec<String>],
    wrong: impl Fn(usize) -> bool,
) -> Option<String> {
    let at = holders.iter().position(|h| wrong(h.len()))?;
    let count = holders.iter().filter(|h| wrong(h.len())).count();
    let end = (at + 40).min(text.len());
    Some(format!(
        "{count} bytes, first at {at} ({:?}) held by {:?}",
        &text[at..end],
        holders[at]
    ))
}

/// A file's own content vector and the vectors of the units inside it must
/// never both hold a byte: the same bytes embedded twice skew every search
/// over them toward this file.
#[tokio::test(flavor = "multi_thread")]
async fn no_byte_of_a_config_style_or_script_file_is_under_two_content_vectors() {
    let counts = ingest_and_count("once");
    let mut offences = Vec::new();
    for (name, text, _) in FILES {
        if let Some(found) = first_offence(text, &counts[name], |n| n > 1) {
            offences.push(format!("{name}: {found}"));
        }
    }
    assert!(
        offences.is_empty(),
        "bytes embedded more than once: {offences:#?}"
    );
}

/// The open nodes of `artifact` under `file`, each with its kind and whether
/// any content vector, open or closed, was ever written for it.
fn content_vectors_by_node(
    conn: &rusqlite::Connection,
    artifact: &str,
    file: &str,
) -> Vec<(String, String, bool)> {
    conn.prepare(&format!(
        "SELECT n.node_id, n.kind, EXISTS (SELECT 1 FROM node_embeddings e \
           WHERE e.artifact_id = n.artifact_id AND e.node_id = n.node_id \
             AND e.facet = 'content') \
         FROM nodes n WHERE n.artifact_id = ?1 AND n.file_path = ?2 \
           AND {open_n}",
        open_n = open_sql("n.")
    ))
    .expect("prepare node vectors")
    .query_map([artifact, file], |row| {
        Ok((row.get(0)?, row.get(1)?, row.get::<_, i64>(2)? != 0))
    })
    .expect("node vectors")
    .collect::<Result<_, _>>()
    .expect("row")
}

/// A TOML table, a CSS rule set and a shell function never embed their own
/// bytes, since the file already does; a Rust function and method in the same
/// ingest still embed theirs, since the carve-out is for these three only.
#[tokio::test(flavor = "multi_thread")]
async fn inner_config_style_and_script_units_embed_no_content_while_a_rust_function_does() {
    let root = tempfile::tempdir().expect("tempdir");
    let data_dir = root.path().join("state");
    let repo = root.path().join("repo");
    std::fs::create_dir_all(&repo).expect("repo dir");
    for (name, text, _) in FILES {
        std::fs::write(repo.join(name), text).expect("write fixture");
    }
    hylla_test_support::fixtures::write_rust_crate(&repo, RUST);
    // Content vectors come from the parse, so no language server is needed.
    crate::settings_rows::declare_no_language_server(&data_dir).await;
    let artifact = "github.com/hylla-io/config-units-with-rust";
    ingest(&data_dir, &repo, &echo_server(), artifact);
    let conn = rusqlite::Connection::open(data_dir.join("hylla.db")).expect("open corpus");

    let mut offences = Vec::new();
    let inner = FILES.iter().map(|(name, _, kind)| (*name, *kind)).chain([(
        hylla_test_support::fixtures::RUST_CRATE_MANIFEST,
        "code.table",
    )]);
    for (file, kind) in inner {
        let nodes = content_vectors_by_node(&conn, artifact, file);
        let file_embeds = nodes
            .iter()
            .any(|(_, k, embedded)| k == hylla_model::node::SOURCE_FILE_KIND && *embedded);
        if !file_embeds {
            offences.push(format!("{file}: its file node holds no content vector"));
        }
        let matching: Vec<_> = nodes.iter().filter(|(_, k, _)| k == kind).collect();
        if matching.is_empty() {
            offences.push(format!("precondition: {file} holds no {kind}"));
        }
        offences.extend(
            matching
                .iter()
                .filter(|(_, _, embedded)| *embedded)
                .map(|(id, _, _)| format!("{file}: {id} ({kind}) embeds its own content")),
        );
    }

    let rust = content_vectors_by_node(&conn, artifact, "lib.rs");
    let functions: Vec<_> = rust
        .iter()
        .filter(|(_, k, _)| k == "code.function_item")
        .collect();
    if functions.len() != 2 {
        offences.push(format!(
            "precondition: lib.rs must hold two function_item nodes, found {functions:?}"
        ));
    }
    offences.extend(
        functions
            .iter()
            .filter(|(_, _, embedded)| !*embedded)
            .map(|(id, _, _)| format!("lib.rs: {id} (function_item) lost its content vector")),
    );
    assert!(offences.is_empty(), "{offences:#?}");
}

/// Every byte of each file sits under exactly one content vector: none is
/// embedded twice, and none — a top-level key, an array of tables, an at-rule,
/// a comment, a top-level command — is left out of every vector.
#[tokio::test(flavor = "multi_thread")]
async fn every_byte_of_a_config_style_or_script_file_is_under_exactly_one_content_vector() {
    let counts = ingest_and_count("exactly");
    let mut offences = Vec::new();
    for (name, text, _) in FILES {
        if let Some(found) = first_offence(text, &counts[name], |n| n == 0) {
            offences.push(format!("{name}: embedded by nothing: {found}"));
        }
        if let Some(found) = first_offence(text, &counts[name], |n| n > 1) {
            offences.push(format!("{name}: embedded more than once: {found}"));
        }
    }
    assert!(
        offences.is_empty(),
        "bytes not under exactly one content vector: {offences:#?}"
    );
}
