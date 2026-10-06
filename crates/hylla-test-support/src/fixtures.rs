//! Real (non-mocked) domain-value fixture builders for
//! [`crate::contract::storage_contract_suite`].
//!
//! These build genuine `hylla-model` values (real `ArtifactRef`/`NodeId`
//! construction, real validation) rather than a fake/stubbed stand-in for a
//! `Storage` adapter's input — the storage contract suite is a port-level
//! test, so "real data" here means well-formed domain objects, not ingested
//! source bytes (that is `hylla-ingest`'s job, exercised with real bage
//! parsing in its own crate).

use hylla_model::{
    ArtifactRef, ChangeSet, HashHex, Locator, Node, NodeCore, NodeIdBuilder, Scope, Snapshot,
    SnapshotWindow,
};

/// A stable fixture artifact identity every contract-suite check can reuse.
///
/// Uses `ArtifactRef::new` (never a struct literal) so the fixture itself
/// exercises the real non-empty-field validation every production caller
/// goes through.
pub fn test_artifact() -> ArtifactRef {
    ArtifactRef::new("github.com/hylla-io/contract-suite-fixture", "main")
        .expect("fixture artifact_id/branch are non-empty by construction")
}

/// Builds one well-formed [`Node`] under `artifact`, named `segment`, opened
/// at `version`.
///
/// `locator: None` deliberately — this is a storage-port fixture, not a
/// byte-addressability fixture, and `hylla_model::node` already proves
/// `None` is a valid locator state (non-byte-addressable content, SPEC
/// §6.6).
pub fn make_node(artifact: &ArtifactRef, segment: &str, version: i64) -> Node {
    Node {
        core: NodeCore {
            id: NodeIdBuilder::new(artifact).segment(segment).build(),
            scope: Scope::Artifact(artifact.clone()),
            kind: "code.Function".into(),
            name: segment.into(),
            locator: None,
            content: None,
            veracity: None,
            embedding_rejected: false,
            external_calls: Vec::new(),
            split_label: None,
            structural_only: false,
        },
        version: SnapshotWindow::open(Snapshot::new(version)),
        enrichment: None,
    }
}

/// Builds a BYTE-ADDRESSABLE node under `artifact`: like [`make_node`] but
/// carrying a [`Locator`] whose `region_hash` anchors `region_hex`, opened at
/// the packed snapshot `snapshot`.
///
/// The GDD working-band advance contract (`Storage::advance_working`) needs a
/// located row to CAS its `region_hash` against — a `locator: None` node has no
/// anchor — so the port-level working-advance check seeds through this builder.
pub fn make_located_node(
    artifact: &ArtifactRef,
    segment: &str,
    snapshot: i64,
    region_hex: &str,
) -> Node {
    let mut node = make_node(artifact, segment, snapshot);
    node.core.locator = Some(Locator {
        file_path: String::from("src/lib.rs").into(),
        start_byte: 0,
        end_byte: 10,
        start_line: 1,
        start_col: 0,
        end_line: 1,
        end_col: 10,
        region_hash: HashHex::parse(region_hex).expect("valid region_hash hex"),
        file_raw_hash: HashHex::parse("ea797be75ac87c05").expect("valid raw-hash hex"),
        file_norm_hash: HashHex::parse("eff696b098387009").expect("valid norm-hash hex"),
    });
    node.core.content = Some(segment.to_string());
    node
}

/// Builds an intentionally-invalid node (empty `name`) for the
/// apply-atomicity check — every node in a batch except this one is
/// well-formed, so the assertion is that the WHOLE batch is rejected.
pub fn make_invalid_node(artifact: &ArtifactRef, segment: &str, version: i64) -> Node {
    let mut node = make_node(artifact, segment, version);
    node.core.name = Default::default();
    node
}

/// Builds `count` distinct, well-formed nodes under `artifact` at `version` —
/// the >100-row fixture the NO-SILENT-CAP check drains in full.
pub fn make_many_nodes(artifact: &ArtifactRef, count: usize, version: i64) -> Vec<Node> {
    (0..count)
        .map(|i| make_node(artifact, &format!("fn_{i}"), version))
        .collect()
}

/// The arity [`embed_content_declaration`] declares, and the arity the echo
/// endpoint it routes to must answer at.
///
/// A consumer holding its own literal diverges silently: the endpoint answers
/// at one width while the corpus vector index was opened at another. Every
/// consumer derives from here so the divergence cannot be spelled.
pub const FIXTURE_EMBEDDING_DIM: usize = 8;

/// The pre-flight cap [`embed_content_declaration`] declares.
///
/// Same hazard as [`FIXTURE_EMBEDDING_DIM`], different leaf: `fallback_policy =
/// "split"` is batch-fatal, so a consumer holding its own stale literal aborts a
/// seeding ingest on a tree the shared declaration accepts. Every consumer
/// derives from here so the divergence cannot be spelled.
pub const FIXTURE_MAX_INPUT_TOKENS: u32 = 32768;

/// The COMPLETE `models.embed_content` declaration plus the provider route it
/// names, routed at `base_url`.
///
/// Every ingest/serve surface rejects a PARTIAL entry — each absent leaf is its
/// own typed reject, never a Hylla-chosen value — so a test cascade that
/// declares less than the whole entry fails at resolution, not at use. Pair with
/// [`crate::fixture_server::spawn_fixture_server`] for a route reachable without
/// a network.
///
/// `auth_mode = "none"`: no key variable is named, so no fixture ever depends on
/// a secret or on ambient env.
///
/// `max_input_tokens` bounds the largest REAL in-repo tree a consumer seeds
/// through this declaration, not any provider's context window — the route is an
/// echo endpoint with no token limit. `fallback_policy = "split"` is
/// batch-fatal, so an under-sized cap aborts the whole seeding ingest rather
/// than publishing a vector-less node. The cap carries headroom over the trees
/// consumers seed today; keeping the policy at `split` means outgrowing it fails
/// loud instead of silently dropping the largest node's vector.
///
/// Both outbound bounds are DECLARED: Hylla mints no timeout, and an omitted
/// bound is a reject rather than an unbounded client.
///
/// # Panics
/// When `base_url` carries any character a TOML basic string cannot hold
/// verbatim — `"`, `\`, a C0 control other than tab, or U+007F — because
/// emitting malformed TOML would surface far from its cause. The C1 range
/// U+0080-U+009F is legal there, so rejecting it would refuse valid input.
pub fn embed_content_declaration(base_url: &str) -> String {
    assert!(
        !base_url
            .chars()
            .any(|c| matches!(c, '"' | '\\' | '\u{7f}') || (c < '\u{20}' && c != '\t')),
        "base_url is emitted as a TOML basic string: {base_url:?}"
    );
    format!(
        "[models.embed_content]\n\
         model = \"fixture/text-embedding-fixture\"\n\
         embedding_dim = {FIXTURE_EMBEDDING_DIM}\n\
         max_input_tokens = {FIXTURE_MAX_INPUT_TOKENS}\n\
         margin = 0\n\
         tokenizer = \"cl100k_base\"\n\
         fallback_policy = \"split\"\n\
         \n\
         [providers.fixture]\n\
         base_url = \"{base_url}\"\n\
         auth_mode = \"none\"\n\
         timeout_ms = 30000\n\
         connect_timeout_ms = 5000\n"
    )
}

/// [`embed_content_declaration`] as the two `settings.db` rows `hylla settings
/// set` stores: `(key, JSON object)` for `models.embed_content` and
/// `providers.fixture`. Same values, so a file-free fixture declares the same
/// route.
pub fn embed_content_rows(base_url: &str) -> [(&'static str, String); 2] {
    [
        (
            "models.embed_content",
            serde_json::json!({
                "model": "fixture/text-embedding-fixture",
                "embedding_dim": FIXTURE_EMBEDDING_DIM,
                "max_input_tokens": FIXTURE_MAX_INPUT_TOKENS,
                "margin": 0,
                "tokenizer": "cl100k_base",
                "fallback_policy": "split",
            })
            .to_string(),
        ),
        (
            "providers.fixture",
            serde_json::json!({
                "base_url": base_url,
                "auth_mode": "none",
                "timeout_ms": 30000,
                "connect_timeout_ms": 5000,
            })
            .to_string(),
        ),
    ]
}

/// The file [`write_rust_crate`] writes beside `lib.rs`, so a caller counting
/// walked files can name both.
pub const RUST_CRATE_MANIFEST: &str = "Cargo.toml";

/// Writes `lib.rs` holding `source` into `dir` with the manifest that makes
/// the directory one crate. A Rust file under no project root is refused by
/// ingest, because rust-analyzer loads nothing for it; `[workspace]` keeps the
/// crate its own workspace wherever the temp dir sits.
///
/// # Panics
/// When either file cannot be written.
pub fn write_rust_crate(dir: &std::path::Path, source: &str) {
    std::fs::write(
        dir.join(RUST_CRATE_MANIFEST),
        "[package]\nname = \"fixture\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n\
         [lib]\npath = \"lib.rs\"\n\n[workspace]\n",
    )
    .expect("write Cargo.toml");
    std::fs::write(dir.join("lib.rs"), source).expect("write lib.rs");
}

/// Wraps `nodes` into the sole atomic write batch `Storage::apply` accepts,
/// with no evictions and no edges — the contract suite only needs node
/// semantics; edge coverage lives in each adapter's own tests.
pub fn make_changeset(scope: Scope, nodes: Vec<Node>) -> ChangeSet {
    ChangeSet {
        scope,
        evict_file_paths: Vec::new(),
        nodes,
        edges: Vec::new(),
    }
}

/// Makes the OPEN corpus row of `node_id` in the SQLite file `db` unreadable,
/// and returns how many rows changed.
///
/// A real read failure on a row that EXISTS: the adapter decodes
/// `structural_only` as 0 or 1 and refuses anything else as a corrupt row, so
/// a caller that reads every failure as "absent" is caught writing over a
/// live identity. The store under test keeps its own connection; this opens a
/// second one on the same file, so nothing of the adapter is stood in for.
/// The schema's own CHECK refuses the value, so this connection alone turns
/// CHECK enforcement off: the damage is what an outside writer leaves behind.
///
/// # Panics
/// If the file cannot be opened or the update fails.
pub fn corrupt_open_node_row(db: &std::path::Path, node_id: &str) -> usize {
    let conn = rusqlite::Connection::open(db).expect("open the corpus file");
    conn.pragma_update(None, "ignore_check_constraints", true)
        .expect("turn CHECK enforcement off on this connection");
    conn.execute(
        "UPDATE nodes SET structural_only = 2 WHERE node_id = ?1 AND version_end IS NULL",
        [node_id],
    )
    .expect("corrupt the open row")
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{collections::BTreeMap, path::Path};

    const BASE_URL: &str = "http://127.0.0.1:1/v1";
    const PLAYWRIGHT_BASE_URL: &str = "http://127.0.0.1:4953/v1";
    const PLAYWRIGHT_DECLARATION_PATH: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/../../app/tests/e2e/fixtures/embedding-declaration.json"
    );

    /// SYNTAX is the assertable half here. RESOLUTION is NOT asserted: this
    /// crate depends on neither `hylla-config` nor `hylla-ingest`, and a
    /// hand-rolled resolver would prove a fixture against itself rather than
    /// against the production one — the consuming crates own that.
    fn parsed(base_url: &str) -> toml::Table {
        let emitted = embed_content_declaration(base_url);
        emitted
            .parse::<toml::Table>()
            .unwrap_or_else(|e| panic!("emitted declaration is not TOML: {e}\n{emitted}"))
    }

    fn collect_declaration_env(
        prefix: &str,
        value: &toml::Value,
        declaration: &mut BTreeMap<String, String>,
    ) {
        match value {
            toml::Value::Table(table) => {
                for (key, value) in table {
                    let prefix = if prefix.is_empty() {
                        format!("HYLLA_{}", key.to_ascii_uppercase())
                    } else {
                        format!("{prefix}__{}", key.to_ascii_uppercase())
                    };
                    collect_declaration_env(&prefix, value, declaration);
                }
            }
            toml::Value::Array(_) => panic!("embedding declaration env cannot encode arrays"),
            toml::Value::String(value) => {
                assert!(declaration.insert(prefix.into(), value.clone()).is_none());
            }
            value => {
                assert!(
                    declaration
                        .insert(prefix.into(), value.to_string())
                        .is_none(),
                    "duplicate declaration env leaf {prefix}"
                );
            }
        }
    }

    fn playwright_declaration_json() -> String {
        let mut declaration = BTreeMap::new();
        collect_declaration_env(
            "",
            &toml::Value::Table(parsed(PLAYWRIGHT_BASE_URL)),
            &mut declaration,
        );
        format!(
            "{}\n",
            serde_json::to_string_pretty(&declaration)
                .expect("embedding declaration env is JSON-serializable")
        )
    }

    #[test]
    fn playwright_embedding_declaration_matches_emitter() {
        let expected = playwright_declaration_json();
        let path = Path::new(PLAYWRIGHT_DECLARATION_PATH);
        if std::env::var("HYLLA_UPDATE_EMBEDDING_DECLARATION").as_deref() == Ok("1") {
            std::fs::write(path, &expected).unwrap_or_else(|error| {
                panic!("failed to write {}: {error}", path.display());
            });
        }
        let committed = std::fs::read_to_string(path).unwrap_or_else(|error| {
            panic!("failed to read committed {}: {error}", path.display());
        });
        assert_eq!(
            committed,
            expected,
            "{} drifted; regenerate with HYLLA_UPDATE_EMBEDDING_DECLARATION=1",
            path.display()
        );
    }

    /// Keyed, never substring: `connect_timeout_ms = 5000` CONTAINS
    /// `timeout_ms = `, so a substring table cannot tell the request timeout
    /// from its absence — the one leaf no-silent-caps cares most about.
    #[test]
    fn declaration_carries_every_leaf_the_resolver_rejects_the_absence_of() {
        let doc = parsed(BASE_URL);
        let embed = doc["models"]["embed_content"].clone();
        for leaf in [
            "model",
            "embedding_dim",
            "max_input_tokens",
            "margin",
            "tokenizer",
            "fallback_policy",
        ] {
            assert!(embed.get(leaf).is_some(), "missing {leaf} in:\n{embed}");
        }
        let provider = doc["providers"]["fixture"].clone();
        for leaf in ["base_url", "auth_mode", "timeout_ms", "connect_timeout_ms"] {
            assert!(
                provider.get(leaf).is_some(),
                "missing {leaf} in:\n{provider}"
            );
        }
        assert_eq!(provider["base_url"].as_str(), Some(BASE_URL));
    }

    /// Values a consumer couples a SEPARATE literal to, or reads as a silent
    /// default. `embedding_dim` must equal the arity consumers spawn their echo
    /// endpoint at, or the corpus vector index rejects every row. `margin = 0`
    /// makes the declared cap the effective one, which guard tests read as
    /// given. The two bounds are the substring-confusable pair, and a
    /// connect bound at or above the request bound would never be reached.
    ///
    /// `model`, `tokenizer` and `fallback_policy` stay presence-only: nothing
    /// outside this emitter pins them, and a drifted value reaches consumers as a
    /// loud resolver reject rather than silently.
    ///
    /// The cap is bounded, never pinned: a consumer seeding a real in-repo tree
    /// under the batch-fatal `split` policy needs an EFFECTIVE cap
    /// (`max_input_tokens - margin`) clear of that tree's largest node. The
    /// floor is deliberately loose rather than tight to any one tree, because
    /// which trees consumers seed moves; it clears by a wide margin every
    /// in-repo tree seeded today, the `fixtures/e2e-seed` crate included. So
    /// lowering the cap or raising the margin toward it reds here rather than
    /// at a devserver start nobody runs in CI.
    #[test]
    fn declaration_binds_the_values_a_consumer_cannot_re_derive() {
        let doc = parsed(BASE_URL);
        let embed = doc["models"]["embed_content"].clone();
        assert_eq!(embed["embedding_dim"].as_integer(), Some(8));
        assert_eq!(embed["margin"].as_integer(), Some(0));
        let effective_cap = embed["max_input_tokens"]
            .as_integer()
            .expect("integer max_input_tokens")
            - embed["margin"].as_integer().expect("integer margin");
        assert!(
            effective_cap >= 27_768,
            "effective cap {effective_cap} leaves no headroom over the largest seeded node"
        );
        let provider = doc["providers"]["fixture"].clone();
        assert_eq!(provider["timeout_ms"].as_integer(), Some(30_000));
        assert_eq!(provider["connect_timeout_ms"].as_integer(), Some(5_000));
    }

    /// Every table, never one: a secret leaf emitted under `models` would be
    /// just as much a secret as one under `providers`.
    fn secret_paths(value: &toml::Value, path: &str, out: &mut Vec<String>) {
        match value {
            toml::Value::Table(table) => {
                for (key, child) in table {
                    let child_path = format!("{path}.{key}");
                    if matches!(key.as_str(), "key_env_var" | "api_key") {
                        out.push(child_path.clone());
                    }
                    secret_paths(child, &child_path, out);
                }
            }
            toml::Value::Array(items) => {
                for (i, item) in items.iter().enumerate() {
                    secret_paths(item, &format!("{path}[{i}]"), out);
                }
            }
            _ => {}
        }
    }

    /// A fixture that named a key variable would make every consumer depend on
    /// ambient env and put a secret one edit away.
    #[test]
    fn declaration_names_no_secret() {
        let doc = parsed(BASE_URL);
        assert_eq!(
            doc["providers"]["fixture"]["auth_mode"].as_str(),
            Some("none")
        );
        let mut found = Vec::new();
        secret_paths(&toml::Value::Table(doc), "", &mut found);
        assert!(found.is_empty(), "secret leaves emitted at {found:?}");
    }

    /// POSITIVE CONTROL for `declaration_names_no_secret`, whose only assertion
    /// is that the collected set is EMPTY — a scanner that collects nothing
    /// satisfies it, so absence there means nothing until the scanner is shown
    /// to find something. The leaf sits three levels down inside the provider
    /// subtree, so a walk that never descends is caught here rather than read as
    /// a clean fixture.
    ///
    /// The name is a sentinel, not a variable anyone sets, and it carries no
    /// value a credential could be mistaken for.
    #[test]
    fn the_secret_scanner_reports_a_nested_secret_leaf() {
        let doc = "[providers.fixture]\nkey_env_var = \"HYLLA_POSCTL_SENTINEL\"\n"
            .parse::<toml::Table>()
            .expect("synthetic positive-control document is TOML");
        let mut found = Vec::new();
        secret_paths(&toml::Value::Table(doc), "", &mut found);
        assert_eq!(
            found,
            vec![".providers.fixture.key_env_var".to_string()],
            "the scanner standing behind declaration_names_no_secret cannot see a secret leaf"
        );
    }

    /// A TOML basic string admits U+0080-U+009F verbatim; rejecting them would
    /// refuse a valid `base_url`.
    #[test]
    fn a_base_url_carrying_c1_controls_is_admitted() {
        let base_url = "http://127.0.0.1:1/v1\u{85}\u{9f}";
        assert_eq!(
            parsed(base_url)["providers"]["fixture"]["base_url"].as_str(),
            Some(base_url)
        );
    }

    #[test]
    #[should_panic(expected = "TOML basic string")]
    fn a_base_url_carrying_delete_fails_loud() {
        let _ = embed_content_declaration("http://127.0.0.1:1/v1\u{7f}");
    }

    #[test]
    #[should_panic(expected = "TOML basic string")]
    fn a_base_url_unrepresentable_in_a_basic_string_fails_loud() {
        let _ = embed_content_declaration("http://127.0.0.1:1/\"v1");
    }

    #[test]
    #[should_panic(expected = "TOML basic string")]
    fn a_base_url_carrying_a_raw_newline_fails_loud() {
        let _ = embed_content_declaration("http://127.0.0.1:1/v1\nmodel = \"smuggled\"");
    }
}
