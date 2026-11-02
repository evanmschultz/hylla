//! Fast integration tier (SPEC "fast" = in-process SQLite, real bage parse,
//! and real-data fixtures, no Docker): [`hylla_ingest::builder::code`]
//! against a REAL [`SqliteStorage`] backing the store-backed slot registry.
//!
//! A rename closes the old identity and opens the current-name identity,
//! without alias edges. Prior summaries remain in historical windows.

use camino::Utf8PathBuf;
use futures::StreamExt;
use hylla_ingest::StorageNodeLookup;
use hylla_ingest::builder::CodeBuilder;
use hylla_ingest::parser::FileParser;
use hylla_model::{
    ArtifactRef, ChangeSet, Enrichment, EnrichmentStatus, Node, NodeId, NodeQuery,
    OwnContentFingerprint, Scope, Snapshot, SnapshotPredicate,
};
use hylla_storage_sqlite::SqliteStorage;
use tempfile::TempDir;

/// The frozen tier-2 substrate subtype set. Asserting the emitted
/// `code.<Family>` subtypes are EXACTLY this set locks the emitter's spelling;
/// that the shipped declaration classes them graph-only is asserted in
/// `hylla-enrich`, which can depend on both sides.
const TIER2_SUBSTRATE_SUBTYPES: [&str; 9] = [
    "Allocation",
    "ResourceAcquisition",
    "ResourceRelease",
    "EarlyReturn",
    "Panic",
    "Defer",
    "Spawn",
    "LockAcquire",
    "LockRelease",
];

/// The `<Subtype>` segment of a `<domain>.<Subtype>` kind (mirrors the
/// enrichment policy's own `subtype` derivation).
fn subtype(kind: &str) -> &str {
    kind.rsplit('.').next().unwrap_or(kind)
}

fn is_tier2(node: &Node) -> bool {
    node.core.kind.as_str().starts_with("code.")
        && TIER2_SUBSTRATE_SUBTYPES.contains(&subtype(node.core.kind.as_str()))
}

/// The lookup every ingest builds with, read from `storage` as it stands now.
/// It is a snapshot of the base, so each build reads a fresh one: a build
/// after an `apply` must see that apply's rows.
async fn base(storage: &SqliteStorage, artifact: &ArtifactRef) -> StorageNodeLookup {
    StorageNodeLookup::read(storage, &Scope::Artifact(artifact.clone()), None)
        .await
        .expect("read the base")
}

fn fixture_rules(language: &str) -> hylla_model::UnitRules {
    use hylla_model::{UnitClass, UnitRules};

    // C and C++ fixtures test identity outside the shipped language set.
    let local_kinds = match language {
        "c" => Some(vec![
            ("file.Source", UnitClass::Container),
            ("struct_specifier", UnitClass::Container),
            ("enum_specifier", UnitClass::Container),
            ("enumerator", UnitClass::GraphOnly),
            ("field_declaration", UnitClass::Unit),
            ("function_definition", UnitClass::Unit),
            ("function_declarator", UnitClass::GraphOnly),
            ("interstitial", UnitClass::GraphOnly),
            ("early_return", UnitClass::GraphOnly),
        ]),
        "cpp" => Some(vec![
            ("file.Source", UnitClass::Container),
            ("struct_specifier", UnitClass::Container),
            ("template_declaration", UnitClass::Container),
            ("field_declaration", UnitClass::Unit),
            ("function_definition", UnitClass::Unit),
            ("function_declarator", UnitClass::GraphOnly),
            ("interstitial", UnitClass::GraphOnly),
            ("early_return", UnitClass::GraphOnly),
        ]),
        _ => None,
    };
    if let Some(kinds) = local_kinds {
        return UnitRules::new(
            language,
            kinds
                .into_iter()
                .map(|(kind, class)| (kind.to_owned(), class)),
        )
        .expect("local fixture declaration");
    }

    hylla_settings::shipped_unit_rules()
        .expect("fixture declarations")
        .into_iter()
        .find(|r| r.language() == language)
        .expect("fixture language")
}

async fn store() -> SqliteStorage {
    let storage = SqliteStorage::open_in_memory().await.expect("open");
    storage.ensure_schema().await.expect("ensure_schema");
    storage
}

fn write_fixture(dir: &TempDir, content: &str) -> Utf8PathBuf {
    let path = Utf8PathBuf::from_path_buf(dir.path().join("lib.rs")).expect("utf8 path");
    std::fs::write(&path, content).expect("write fixture");
    path
}

/// The primary node id `CodeBuilder` mints for the top-level `fn foo`
/// declaration in `lib.rs`, under `artifact`.
fn foo_decl_id(nodes: &[Node]) -> NodeId {
    foo_decl_id_named(nodes, "foo")
}

/// The primary node id `CodeBuilder` mints for the top-level function
/// declaration named `name`, generalizing [`foo_decl_id`] to fixtures with
/// more than one top-level function.
fn foo_decl_id_named(nodes: &[Node], name: &str) -> NodeId {
    nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "code.function_item" && n.core.name.as_str() == name)
        .unwrap_or_else(|| panic!("{name} decl node present"))
        .core
        .id
        .clone()
}

fn rename_current_name_id(artifact: &ArtifactRef, name: &str) -> NodeId {
    hylla_model::NodeIdBuilder::new(artifact)
        .segment("src/route.rs")
        .segment(name)
        .build()
}

fn rename_current_name_contains(
    out: &hylla_ingest::builder::BuildOutput,
    artifact: &ArtifactRef,
    names: &[&str],
) {
    let file = hylla_model::NodeIdBuilder::new(artifact)
        .segment("src/route.rs")
        .build();
    let mut expected: Vec<_> = names
        .iter()
        .map(|name| (file.clone(), rename_current_name_id(artifact, name)))
        .chain((0..names.len()).map(|index| {
            (
                file.clone(),
                rename_current_name_id(artifact, &format!("#interstitial:{index}")),
            )
        }))
        .collect();
    let mut actual = Vec::new();
    assert_eq!(
        out.edges.len(),
        names.len() * 2,
        "declarations and newline pieces only"
    );
    for edge in &out.edges {
        assert_eq!(edge.edge_family, hylla_model::EdgeFamily::Contains);
        assert_eq!(edge.scope, Scope::Artifact(artifact.clone()));
        assert!(
            edge.span.is_some(),
            "every fixture edge addresses a source piece"
        );
        actual.push((edge.from.clone(), edge.to.clone()));
    }
    expected.sort_by(|a, b| a.1.as_str().cmp(b.1.as_str()));
    actual.sort_by(|a, b| a.1.as_str().cmp(b.1.as_str()));
    assert_eq!(actual, expected, "exact nonempty containment endpoints");
}

async fn rename_current_name_build_apply(
    storage: &SqliteStorage,
    artifact: &ArtifactRef,
    snapshot: i64,
    source: &[u8],
    names: &[&str],
) -> Vec<Node> {
    use hylla_model::{UnitClass, UnitRules};
    let rules = UnitRules::new(
        "rust",
        [
            ("file.Source".into(), UnitClass::Container),
            ("function_item".into(), UnitClass::Unit),
            ("interstitial".into(), UnitClass::GraphOnly),
        ],
    )
    .unwrap();
    let parsed = FileParser::new()
        .parse_bytes(camino::Utf8Path::new("src/route.rs"), source)
        .unwrap();
    assert_eq!(
        parsed
            .blocks
            .iter()
            .map(|block| block.name.as_str())
            .collect::<Vec<_>>(),
        names
    );
    let out = CodeBuilder::new(&base(storage, artifact).await, &rules)
        .build_file(artifact, Snapshot::new(snapshot), &parsed)
        .await
        .unwrap();
    for name in names {
        let node = code_own_key_node(&out.nodes, "code.function_item", name);
        assert_eq!(
            node.core.id,
            rename_current_name_id(artifact, name),
            "current name owns its path"
        );
    }
    rename_current_name_contains(&out, artifact, names);
    let nodes = out.nodes.clone();
    storage
        .apply(ChangeSet {
            scope: Scope::Artifact(artifact.clone()),
            evict_file_paths: if snapshot == 1 {
                Vec::new()
            } else {
                vec!["src/route.rs".into()]
            },
            nodes: out.nodes,
            edges: out.edges,
        })
        .await
        .expect("apply real builder output");
    nodes
}

async fn rename_current_name_history(
    storage: &SqliteStorage,
    artifact: &ArtifactRef,
    snapshot: i64,
    name: &str,
    content: &str,
) {
    let rows: Vec<_> = storage
        .nodes(NodeQuery {
            scope: Some(Scope::Artifact(artifact.clone())),
            snapshot: Some(SnapshotPredicate::at(Snapshot::new(snapshot))),
            ..Default::default()
        })
        .map(|row| row.unwrap())
        .collect()
        .await;
    let node = code_own_key_node(&rows, "code.function_item", name);
    assert_eq!(node.core.id, rename_current_name_id(artifact, name));
    assert_eq!(node.core.content.as_deref(), Some(content));
}

async fn rename_current_name_case(
    kind: &str,
    before: &[u8],
    after: &[u8],
    old_name: &str,
    new_name: &str,
) {
    use hylla_model::{UnitClass, UnitRules};

    let storage = store().await;
    let artifact = ArtifactRef::new("example/rename-current-name", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let path = camino::Utf8Path::new("src/route.rs");
    let rules = UnitRules::new(
        "rust",
        [
            ("file.Source".into(), UnitClass::Container),
            ("function_item".into(), UnitClass::Unit),
            ("use_declaration".into(), UnitClass::GraphOnly),
            ("interstitial".into(), UnitClass::GraphOnly),
        ],
    )
    .unwrap();
    let parser = FileParser::new();
    let parsed_before = parser
        .parse_bytes(path, before)
        .expect("real baseline parse");
    assert_eq!(
        parsed_before
            .blocks
            .iter()
            .filter(|block| format!("code.{}", block.kind) == kind)
            .map(|block| block.name.as_str())
            .collect::<Vec<_>>(),
        vec![old_name]
    );
    let baseline = CodeBuilder::new(&base(&storage, &artifact).await, &rules)
        .build_file(&artifact, Snapshot::new(1), &parsed_before)
        .await
        .expect("baseline build");
    let declaration = |nodes: &[Node]| {
        let declarations: Vec<_> = nodes
            .iter()
            .filter(|node| node.core.kind.as_str() == kind)
            .collect();
        assert_eq!(declarations.len(), 1, "one real parsed declaration");
        (*declarations[0]).clone()
    };
    let original = declaration(&baseline.nodes);
    let old_id = rename_current_name_id(&artifact, old_name);
    let new_id = rename_current_name_id(&artifact, new_name);
    assert_eq!(original.core.name.as_str(), old_name);
    assert_eq!(original.core.id, old_id);
    rename_current_name_contains(&baseline, &artifact, &[old_name]);
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: baseline.nodes,
            edges: baseline.edges,
        })
        .await
        .expect("persist baseline");
    assert_eq!(
        storage
            .get_node(&scope, &original.core.id)
            .await
            .unwrap()
            .core
            .name,
        original.core.name
    );

    let replay = CodeBuilder::new(&base(&storage, &artifact).await, &rules)
        .build_file(&artifact, Snapshot::new(2), &parsed_before)
        .await
        .expect("identical replay build");
    assert_eq!(declaration(&replay.nodes).core.id, original.core.id);
    rename_current_name_contains(&replay, &artifact, &[old_name]);
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: vec![path.to_owned()],
            nodes: replay.nodes,
            edges: replay.edges,
        })
        .await
        .expect("typed file eviction accepts identical replay");
    assert_eq!(
        storage
            .get_node(&scope, &original.core.id)
            .await
            .unwrap()
            .core
            .name,
        original.core.name
    );

    let parsed_after = parser.parse_bytes(path, after).expect("real renamed parse");
    let parsed_names: Vec<_> = parsed_after
        .blocks
        .iter()
        .filter(|block| format!("code.{}", block.kind) == kind)
        .map(|block| block.name.as_str())
        .collect();
    assert_eq!(parsed_names, vec![new_name], "literal parser name oracle");
    assert_ne!(new_id, old_id, "fixture changes the name-derived id");
    let renamed = CodeBuilder::new(&base(&storage, &artifact).await, &rules)
        .build_file(&artifact, Snapshot::new(3), &parsed_after)
        .await
        .expect("rename build");
    assert_eq!(
        declaration(&renamed.nodes).core.id,
        new_id,
        "a renamed declaration must use its current-name id, not a prior slot owner"
    );
    assert_eq!(declaration(&renamed.nodes).core.name.as_str(), new_name);
    rename_current_name_contains(&renamed, &artifact, &[new_name]);
    let emitted_ids: std::collections::HashSet<_> =
        renamed.nodes.iter().map(|node| &node.core.id).collect();
    for edge in &renamed.edges {
        assert!(
            emitted_ids.contains(&edge.from),
            "missing emitted source: {edge:?}"
        );
        assert!(
            emitted_ids.contains(&edge.to),
            "missing emitted target: {edge:?}"
        );
    }
    let emitted_edges = renamed.edges.clone();
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: vec![path.to_owned()],
            nodes: renamed.nodes,
            edges: renamed.edges,
        })
        .await
        .expect("typed file eviction applies the current-name graph");
    let current: Vec<Node> = storage
        .nodes(NodeQuery {
            scope: Some(scope.clone()),
            ..Default::default()
        })
        .map(|row| row.expect("current node"))
        .collect()
        .await;
    let head = current
        .iter()
        .find(|node| node.core.id == new_id)
        .expect("current-name node opens at HEAD");
    assert_eq!(head.core.name.as_str(), new_name);
    assert!(
        current.iter().all(|node| node.core.id != original.core.id),
        "old current node must close after file eviction"
    );
    for edge in &emitted_edges {
        for endpoint in [&edge.from, &edge.to] {
            storage
                .get_node(&scope, endpoint)
                .await
                .expect("emitted endpoint exists at HEAD");
        }
    }
    let historical: Vec<Node> = storage
        .nodes(NodeQuery {
            scope: Some(scope),
            snapshot: Some(SnapshotPredicate::at(Snapshot::new(1))),
            ..Default::default()
        })
        .map(|row| row.expect("historical node"))
        .collect()
        .await;
    let old = historical
        .iter()
        .find(|node| node.core.id == original.core.id)
        .expect("old name remains in history");
    assert_eq!(old.core.name.as_str(), old_name);
    assert_eq!(old.core.content, original.core.content);
    assert!(
        old.version.version_end.is_some(),
        "historical old-name window is closed"
    );
}

#[tokio::test]
async fn rename_current_name_function_opens_new_identity_without_alias() {
    rename_current_name_case(
        "code.function_item",
        b"fn old_target() -> i32 { 11 }\n",
        b"fn new_target() -> i32 { 11 }\n",
        "old_target",
        "new_target",
    )
    .await;
}

#[tokio::test]
async fn rename_current_name_route_use_declaration_opens_new_identity_without_alias() {
    rename_current_name_case(
        "code.use_declaration",
        b"pub use crate::targets::old_target;\n",
        b"pub use crate::targets::new_target;\n",
        "crate::targets::old_target",
        "crate::targets::new_target",
    )
    .await;
}

#[tokio::test]
async fn rename_current_name_identical_post_rename_ingest_keeps_current_id() {
    let storage = store().await;
    let artifact = ArtifactRef::new("example/rename-replay", "main").unwrap();
    rename_current_name_build_apply(
        &storage,
        &artifact,
        1,
        b"fn foo() -> i32 { 11 }\n",
        &["foo"],
    )
    .await;
    rename_current_name_build_apply(
        &storage,
        &artifact,
        2,
        b"fn bar() -> i32 { 11 }\n",
        &["bar"],
    )
    .await;
    let replay = rename_current_name_build_apply(
        &storage,
        &artifact,
        3,
        b"fn bar() -> i32 { 11 }\n",
        &["bar"],
    )
    .await;
    assert_eq!(
        foo_decl_id_named(&replay, "bar"),
        rename_current_name_id(&artifact, "bar")
    );
    rename_current_name_history(&storage, &artifact, 1, "foo", "fn foo() -> i32 { 11 }").await;
    rename_current_name_history(&storage, &artifact, 2, "bar", "fn bar() -> i32 { 11 }").await;
    rename_current_name_history(&storage, &artifact, 3, "bar", "fn bar() -> i32 { 11 }").await;
}

#[tokio::test]
async fn rename_current_name_reintroduced_old_name_has_distinct_history() {
    let storage = store().await;
    let artifact = ArtifactRef::new("example/rename-reuse", "main").unwrap();
    rename_current_name_build_apply(
        &storage,
        &artifact,
        1,
        b"fn foo() -> i32 { 11 }\n",
        &["foo"],
    )
    .await;
    rename_current_name_build_apply(
        &storage,
        &artifact,
        2,
        b"fn bar() -> i32 { 11 }\n",
        &["bar"],
    )
    .await;
    let nodes = rename_current_name_build_apply(
        &storage,
        &artifact,
        3,
        b"fn bar() -> i32 { 11 }\nfn foo() -> i32 { 29 }\n",
        &["bar", "foo"],
    )
    .await;
    assert_ne!(
        foo_decl_id_named(&nodes, "foo"),
        foo_decl_id_named(&nodes, "bar")
    );
    rename_current_name_history(&storage, &artifact, 1, "foo", "fn foo() -> i32 { 11 }").await;
    rename_current_name_history(&storage, &artifact, 3, "foo", "fn foo() -> i32 { 29 }").await;
    rename_current_name_history(&storage, &artifact, 3, "bar", "fn bar() -> i32 { 11 }").await;
    let middle: Vec<_> = storage
        .nodes(NodeQuery {
            scope: Some(Scope::Artifact(artifact.clone())),
            snapshot: Some(SnapshotPredicate::at(Snapshot::new(2))),
            ..Default::default()
        })
        .map(|row| row.unwrap())
        .collect()
        .await;
    assert!(
        !middle
            .iter()
            .any(|node| node.core.id == rename_current_name_id(&artifact, "foo")),
        "old foo window must be closed before a new foo exists"
    );
}

#[tokio::test]
async fn rename_current_name_swap_preserves_literal_body_witnesses() {
    let storage = store().await;
    let artifact = ArtifactRef::new("example/rename-swap", "main").unwrap();
    rename_current_name_build_apply(
        &storage,
        &artifact,
        1,
        b"fn foo() -> i32 { 11 }\nfn bar() -> i32 { 29 }\n",
        &["foo", "bar"],
    )
    .await;
    rename_current_name_build_apply(
        &storage,
        &artifact,
        2,
        b"fn bar() -> i32 { 11 }\nfn foo() -> i32 { 29 }\n",
        &["bar", "foo"],
    )
    .await;
    for (snapshot, name, content) in [
        (1, "foo", "fn foo() -> i32 { 11 }"),
        (1, "bar", "fn bar() -> i32 { 29 }"),
        (2, "foo", "fn foo() -> i32 { 29 }"),
        (2, "bar", "fn bar() -> i32 { 11 }"),
    ] {
        rename_current_name_history(&storage, &artifact, snapshot, name, content).await;
    }
}

#[tokio::test]
async fn rename_current_name_outgoing_expresses_closes_with_old_identity() {
    use hylla_model::{
        ConfidenceTier, Edge, EdgeFamily, EdgeQuery, NodeCore, NodeIdBuilder, SnapshotWindow,
    };
    let storage = store().await;
    let artifact = ArtifactRef::new("example/rename-expresses", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    rename_current_name_build_apply(
        &storage,
        &artifact,
        1,
        b"fn foo() -> i32 { 11 }\n",
        &["foo"],
    )
    .await;
    let concept_id = NodeIdBuilder::new(&hylla_model::corpus_concept_namespace())
        .segment("rename-witness")
        .build();
    storage
        .apply(ChangeSet {
            scope: Scope::Corpus,
            evict_file_paths: Vec::new(),
            nodes: vec![Node {
                core: NodeCore {
                    id: concept_id.clone(),
                    scope: Scope::Corpus,
                    kind: "concept.Concept".into(),
                    name: "rename-witness".into(),
                    locator: None,
                    content: Some("A rename witness".into()),
                    veracity: None,
                    own_content_fingerprint: None,
                    embedding_rejected: false,
                    external_calls: Vec::new(),
                    split_label: None,
                    structural_only: false,
                },
                version: SnapshotWindow::open(Snapshot::new(1)),
                enrichment: None,
            }],
            edges: Vec::new(),
        })
        .await
        .expect("persist valid corpus concept endpoint");
    let membership = Edge {
        from: rename_current_name_id(&artifact, "foo"),
        to: concept_id.clone(),
        edge_family: EdgeFamily::DependsOn,
        relation_kind: Some("expresses".into()),
        scope: scope.clone(),
        algo_provenance: "hylla-concept@0.0.1".into(),
        confidence: 1.0,
        confidence_tier: ConfidenceTier::Inferred,
        veracity: None,
        span: None,
        version: SnapshotWindow::open(Snapshot::new(1)),
    };
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: Vec::new(),
            edges: vec![membership.clone()],
        })
        .await
        .expect("real storage accepts artifact-to-corpus expresses membership");
    let query = EdgeQuery {
        scope: Some(scope.clone()),
        kinds: vec!["expresses".into()],
        from: Some(membership.from.clone()),
        to: Some(concept_id.clone()),
        ..Default::default()
    };
    let accepted: Vec<_> = storage
        .edges(query.clone())
        .map(|row| row.unwrap())
        .collect()
        .await;
    assert_eq!(
        accepted,
        vec![membership.clone()],
        "nonempty accepted cross-surface control"
    );
    rename_current_name_build_apply(
        &storage,
        &artifact,
        2,
        b"fn foo() -> i32 { 11 }\n",
        &["foo"],
    )
    .await;
    let retained: Vec<_> = storage
        .edges(query.clone())
        .map(|row| row.unwrap())
        .collect()
        .await;
    assert_eq!(
        retained,
        vec![membership.clone()],
        "unchanged live source keeps cross-surface membership"
    );
    rename_current_name_build_apply(
        &storage,
        &artifact,
        3,
        b"fn bar() -> i32 { 11 }\n",
        &["bar"],
    )
    .await;
    let current: Vec<_> = storage
        .edges(query.clone())
        .map(|row| row.unwrap())
        .collect()
        .await;
    assert_eq!(
        current.len(),
        0,
        "expresses from the retired old ID must close, not dangle at HEAD"
    );
    let historical: Vec<_> = storage
        .edges(EdgeQuery {
            snapshot: Some(SnapshotPredicate::at(Snapshot::new(1))),
            ..query
        })
        .map(|row| row.unwrap())
        .collect()
        .await;
    assert_eq!(
        historical.len(),
        1,
        "old membership remains in its historical window"
    );
    assert_eq!(historical[0].from, membership.from);
    assert_eq!(historical[0].to, concept_id);
    assert_eq!(historical[0].version.version_end, Some(Snapshot::new(3)));
    storage
        .get_node(&Scope::Corpus, &historical[0].to)
        .await
        .expect("concept stays live");
}

#[tokio::test]
async fn builder_code_rename_reingest_opens_current_id_without_alias_and_preserves_history() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let dir = TempDir::new().unwrap();

    // Snapshot 1: `fn foo`.
    let path = write_fixture(&dir, "fn foo() -> i32 {\n    1\n}\n");
    let parsed_v1 = FileParser::new().parse_file(&path).unwrap();
    let out_v1 = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(1), &parsed_v1)
        .await
        .expect("build v1");
    let primary_id = foo_decl_id(&out_v1.nodes);

    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: out_v1.nodes,
            edges: out_v1.edges,
        })
        .await
        .expect("apply v1");

    // Attach a summary to the v1 row directly (simulating the enrichment
    // pipeline), re-applied at the SAME version_start so it updates the
    // still-open v1 row in place rather than opening a new window.
    let mut enriched = storage.get_node(&scope, &primary_id).await.unwrap();
    enriched.enrichment = Some(Enrichment {
        algo_provenance: "summarize@0.1.0".into(),
        algo_version: "v1".into(),
        review_due: false,
        last_reviewed_at: None,
        review_pass: 1,
        status: EnrichmentStatus::Enriched,
        summary: "foo does the thing".to_string(),
    });
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: vec![enriched],
            edges: Vec::new(),
        })
        .await
        .expect("attach summary");

    // Snapshot 2: the SAME top-level function, renamed `foo` -> `bar`.
    let path_v2 = write_fixture(&dir, "fn bar() -> i32 {\n    1\n}\n");
    let parsed_v2 = FileParser::new().parse_file(&path_v2).unwrap();
    let out_v2 = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(2), &parsed_v2)
        .await
        .expect("build v2");

    // The current name owns the new identity.
    let renamed_primary = out_v2
        .nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "code.function_item")
        .expect("renamed decl node present")
        .core
        .id
        .clone();
    assert_ne!(renamed_primary, primary_id);
    assert_eq!(
        renamed_primary,
        hylla_model::NodeIdBuilder::new(&artifact)
            .segment(parsed_v2.file_path.as_str())
            .segment("bar")
            .build()
    );
    assert!(out_v2.edges.iter().all(|edge| edge.label() != "renamed-to"));

    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: vec![parsed_v2.file_path.as_str().into()],
            nodes: out_v2.nodes,
            edges: out_v2.edges,
        })
        .await
        .expect("apply v2");

    assert!(storage.get_node(&scope, &primary_id).await.is_err());
    let head = storage
        .get_node(&scope, &renamed_primary)
        .await
        .expect("current id resolves at head");
    assert_eq!(head.core.name.as_str(), "bar");
    assert_eq!(
        head.enrichment, None,
        "a fresh structural re-ingest never fabricates enrichment state"
    );

    let edges: Vec<_> = storage
        .edges(hylla_model::EdgeQuery {
            scope: Some(scope.clone()),
            kinds: vec!["renamed-to".into()],
            ..Default::default()
        })
        .map(|r| r.expect("stream item"))
        .collect()
        .await;
    assert!(edges.is_empty());

    // The closed identity retains its summary for historical queries.
    let mut historical: Vec<Node> = storage
        .nodes(NodeQuery {
            scope: Some(scope),
            snapshot: Some(SnapshotPredicate::at(Snapshot::new(1))),
            ..Default::default()
        })
        .map(|r| r.expect("stream item"))
        .collect()
        .await;
    let historical_primary = historical
        .iter()
        .position(|n| n.core.id == primary_id)
        .expect("primary id present in v1 history");
    let historical_primary = historical.remove(historical_primary);
    assert_eq!(historical_primary.core.name.as_str(), "foo");
    assert!(
        historical_primary.enrichment.is_some(),
        "the summary attached under the primary id must still be reachable via as_of(1)"
    );
}

#[tokio::test]
async fn builder_code_stable_reingest_of_an_unrenamed_decl_keeps_the_same_id_and_mints_no_alias_edge()
 {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/stable", "main").unwrap();
    let dir = TempDir::new().unwrap();

    let path = write_fixture(&dir, "fn foo() -> i32 {\n    1\n}\n");
    let parsed = FileParser::new().parse_file(&path).unwrap();

    let out_v1 = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(1), &parsed)
        .await
        .unwrap();
    let id_v1 = foo_decl_id(&out_v1.nodes);
    storage
        .apply(ChangeSet {
            scope: Scope::Artifact(artifact.clone()),
            evict_file_paths: Vec::new(),
            nodes: out_v1.nodes,
            edges: out_v1.edges,
        })
        .await
        .unwrap();

    // Re-ingest the SAME (unchanged) source at a later version.
    let out_v2 = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(2), &parsed)
        .await
        .unwrap();
    let id_v2 = foo_decl_id(&out_v2.nodes);

    assert_eq!(id_v1, id_v2, "an unrenamed decl keeps the same id");
    assert!(
        out_v2.edges.iter().all(|e| e.label() != "renamed-to"),
        "no rename alias edge is minted when nothing was renamed"
    );
}

/// Containment acceptance: a nested `impl` method is `contains`-linked from the
/// `impl` block (not the file). `build_file` mints no `imports` edge: a single
/// file cannot decide its own cross-file targets, and cross-file edges come from
/// a language server. This locks that a per-file build emits ZERO `imports` edges.
#[tokio::test]
async fn builder_code_containment_edges_are_built_and_no_per_file_import_edge_is_minted() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/edges", "main").unwrap();
    let dir = TempDir::new().unwrap();

    let path = write_fixture(
        &dir,
        "use std::collections::HashMap;\n\nimpl Foo {\n    fn method(&self) {}\n}\n",
    );
    let parsed = FileParser::new().parse_file(&path).unwrap();
    let out = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(1), &parsed)
        .await
        .unwrap();

    let impl_id = out
        .nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "code.impl_item")
        .expect("impl node present")
        .core
        .id
        .clone();
    let method_id = out
        .nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "code.function_item")
        .expect("method node present")
        .core
        .id
        .clone();

    let contains = out
        .edges
        .iter()
        .find(|e| e.label() == "contains" && e.to == method_id)
        .expect("contains edge from the impl block to its method");
    assert_eq!(contains.from, impl_id);
    assert_eq!(
        contains.confidence_tier,
        hylla_model::ConfidenceTier::Extracted
    );

    assert!(
        out.edges.iter().all(|e| e.label() != "imports"),
        "build_file must mint NO imports edge (XH2 moved import linkage to the \
         corpus-level cross-file pass): {:?}",
        out.edges
    );
}

/// Regression for the QA-reported blocker: inserting a brand-new same-kind
/// sibling declaration ABOVE two byte-for-byte-unchanged siblings must NOT
/// misattribute either unchanged decl's identity to the new one, must NOT
/// produce a duplicate/colliding `NodeId`, and must NOT mint a fabricated
/// `renamed-to` edge for either untouched decl. v1 = `fn foo(){1}\nfn
/// bar(){2}`; v2 = `fn baz(){3}\nfn foo(){1}\nfn bar(){2}` (`baz` inserted
/// above `foo`/`bar`, which are unchanged — not renamed).
#[tokio::test]
async fn builder_code_sibling_insertion_above_unchanged_decls_does_not_misattribute_identity() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/insert-sibling", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let dir = TempDir::new().unwrap();

    // Snapshot 1: `foo` then `bar`, both top-level.
    let path = write_fixture(
        &dir,
        "fn foo() -> i32 {\n    1\n}\nfn bar() -> i32 {\n    2\n}\n",
    );
    let parsed_v1 = FileParser::new().parse_file(&path).unwrap();
    let out_v1 = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(1), &parsed_v1)
        .await
        .expect("build v1");
    let foo_id_v1 = foo_decl_id(&out_v1.nodes);
    let bar_id_v1 = out_v1
        .nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "code.function_item" && n.core.name.as_str() == "bar")
        .expect("bar decl node present")
        .core
        .id
        .clone();
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: out_v1.nodes,
            edges: out_v1.edges,
        })
        .await
        .expect("apply v1");

    // Snapshot 2: `baz` inserted ABOVE `foo`/`bar` — `foo` and `bar` are
    // byte-for-byte unchanged, not renamed.
    let path_v2 = write_fixture(
        &dir,
        "fn baz() -> i32 {\n    3\n}\nfn foo() -> i32 {\n    1\n}\nfn bar() -> i32 {\n    2\n}\n",
    );
    let parsed_v2 = FileParser::new().parse_file(&path_v2).unwrap();
    let out_v2 = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(2), &parsed_v2)
        .await
        .expect("build v2 — must not error on a resolution collision");

    // No duplicate/colliding NodeIds across the whole v2 BuildOutput.
    let decl_nodes: Vec<_> = out_v2
        .nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == "code.function_item")
        .collect();
    assert_eq!(decl_nodes.len(), 3, "baz, foo, bar decl nodes total");
    let unique_ids: std::collections::HashSet<_> =
        decl_nodes.iter().map(|n| n.core.id.clone()).collect();
    assert_eq!(
        unique_ids.len(),
        3,
        "every decl node must resolve a DISTINCT primary id"
    );

    // `foo` and `bar` keep their v1 ids unchanged; `baz` is a fresh id
    // distinct from both (never inherits `foo`'s prior identity).
    let foo_id_v2 = decl_nodes
        .iter()
        .find(|n| n.core.name.as_str() == "foo")
        .expect("foo decl still resolves as foo")
        .core
        .id
        .clone();
    let bar_id_v2 = decl_nodes
        .iter()
        .find(|n| n.core.name.as_str() == "bar")
        .expect("bar decl still resolves as bar")
        .core
        .id
        .clone();
    let baz_id_v2 = decl_nodes
        .iter()
        .find(|n| n.core.name.as_str() == "baz")
        .expect("baz decl present")
        .core
        .id
        .clone();
    assert_eq!(foo_id_v2, foo_id_v1, "unchanged foo keeps its v1 id");
    assert_eq!(bar_id_v2, bar_id_v1, "unchanged bar keeps its v1 id");
    assert_ne!(baz_id_v2, foo_id_v1, "baz must NOT inherit foo's id");
    assert_ne!(baz_id_v2, bar_id_v1, "baz must NOT inherit bar's id");

    // No fabricated `renamed-to` edges: nothing was actually renamed.
    assert!(
        out_v2.edges.iter().all(|e| e.label() != "renamed-to"),
        "inserting an unrelated new sibling must never mint a rename alias edge"
    );

    // Applying v2 to storage must not fail on an id collision either.
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: out_v2.nodes,
            edges: out_v2.edges,
        })
        .await
        .expect("apply v2");

    let head_foo = storage
        .get_node(&scope, &foo_id_v1)
        .await
        .expect("foo's stable id still resolves at head");
    assert_eq!(head_foo.core.name.as_str(), "foo");
    let head_bar = storage
        .get_node(&scope, &bar_id_v1)
        .await
        .expect("bar's stable id still resolves at head");
    assert_eq!(head_bar.core.name.as_str(), "bar");
}

/// A new sibling and a renamed declaration each need their current-name
/// identity. Neither may inherit the removed name's ordinal-slot owner.
#[tokio::test]
async fn builder_code_rename_plus_new_sibling_inserted_before_it_does_not_misattribute_identity() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/rename-plus-new-sibling", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let dir = TempDir::new().unwrap();

    // Snapshot 1: just `widgetHandler`.
    let path = write_fixture(&dir, "fn widgetHandler() -> i32 {\n    1\n}\n");
    let parsed_v1 = FileParser::new().parse_file(&path).unwrap();
    let out_v1 = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(1), &parsed_v1)
        .await
        .expect("build v1");
    let a_id_v1 = foo_decl_id_named(&out_v1.nodes, "widgetHandler");
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: out_v1.nodes,
            edges: out_v1.edges,
        })
        .await
        .expect("apply v1");

    // Snapshot 2: `totallyNewThing` (brand new, unrelated name) inserted
    // ABOVE `widgetHandler`, which is renamed in place to
    // `widgetHandlerV2` in the SAME re-ingest.
    let path_v2 = write_fixture(
        &dir,
        "fn totallyNewThing() -> i32 {\n    9\n}\nfn widgetHandlerV2() -> i32 {\n    1\n}\n",
    );
    let parsed_v2 = FileParser::new().parse_file(&path_v2).unwrap();
    let out_v2 = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(2), &parsed_v2)
        .await
        .expect("build v2");

    let decl_nodes: Vec<_> = out_v2
        .nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == "code.function_item")
        .collect();
    assert_eq!(decl_nodes.len(), 2, "totallyNewThing, widgetHandlerV2");

    let b_id_v2 = decl_nodes
        .iter()
        .find(|n| n.core.name.as_str() == "totallyNewThing")
        .expect("totallyNewThing decl present")
        .core
        .id
        .clone();
    let a2_id_v2 = decl_nodes
        .iter()
        .find(|n| n.core.name.as_str() == "widgetHandlerV2")
        .expect("widgetHandlerV2 decl present")
        .core
        .id
        .clone();

    // B must mint a FRESH id, never inheriting A's stable id.
    assert_ne!(
        b_id_v2, a_id_v1,
        "the brand-new sibling must not inherit the renamed decl's stable id"
    );
    assert_ne!(a2_id_v2, a_id_v1, "a rename opens a new identity");
    assert_eq!(
        a2_id_v2,
        hylla_model::NodeIdBuilder::new(&artifact)
            .segment(parsed_v2.file_path.as_str())
            .segment("widgetHandlerV2")
            .build()
    );
    assert_ne!(a2_id_v2, b_id_v2);
    assert!(out_v2.edges.iter().all(|edge| edge.label() != "renamed-to"));

    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: out_v2.nodes,
            edges: out_v2.edges,
        })
        .await
        .expect("apply v2");
}

/// A genuinely AMBIGUOUS ordinal-fallback tie must never be broken by
/// falling back to source position (module doc + `resolve_unmatched_group`
/// doc): when a brand-new sibling's name shares AS MUCH prefix-similarity
/// with a stale recorded slug as the actually-renamed sibling does, neither
/// candidate may claim the stale slot — both must mint fresh identities
/// rather than let position silently pick a (possibly wrong) winner. v1 =
/// `fn abc(){1}`; v2 = `fn abe(){2}\nfn abd(){1}` (`abc` was renamed in
/// place to `abd`, and `abe` is a brand-new sibling inserted before it);
/// `abe` and `abd` are equally prefix-similar to `abc` (2 shared leading
/// chars each), so this is a genuine tie, not the unambiguous case the
/// prior test covers.
#[tokio::test]
async fn builder_code_ambiguous_name_similarity_tie_mints_fresh_ids_for_both_never_guesses_by_position()
 {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/ambiguous-tie", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let dir = TempDir::new().unwrap();

    let path = write_fixture(&dir, "fn abc() -> i32 {\n    1\n}\n");
    let parsed_v1 = FileParser::new().parse_file(&path).unwrap();
    let out_v1 = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(1), &parsed_v1)
        .await
        .expect("build v1");
    let abc_id_v1 = foo_decl_id_named(&out_v1.nodes, "abc");
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: out_v1.nodes,
            edges: out_v1.edges,
        })
        .await
        .expect("apply v1");

    let path_v2 = write_fixture(
        &dir,
        "fn abe() -> i32 {\n    2\n}\nfn abd() -> i32 {\n    1\n}\n",
    );
    let parsed_v2 = FileParser::new().parse_file(&path_v2).unwrap();
    let out_v2 = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(2), &parsed_v2)
        .await
        .expect("build v2");

    let decl_nodes: Vec<_> = out_v2
        .nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == "code.function_item")
        .collect();
    assert_eq!(decl_nodes.len(), 2, "abe, abd");
    let unique_ids: std::collections::HashSet<_> =
        decl_nodes.iter().map(|n| n.core.id.clone()).collect();
    assert_eq!(unique_ids.len(), 2, "abe and abd must resolve DISTINCT ids");

    let abe_id_v2 = decl_nodes
        .iter()
        .find(|n| n.core.name.as_str() == "abe")
        .expect("abe decl present")
        .core
        .id
        .clone();
    let abd_id_v2 = decl_nodes
        .iter()
        .find(|n| n.core.name.as_str() == "abd")
        .expect("abd decl present")
        .core
        .id
        .clone();

    assert_ne!(
        abe_id_v2, abc_id_v1,
        "the brand-new abe must not inherit abc's id purely because it \
         landed at abc's old ordinal position"
    );
    assert_ne!(
        abd_id_v2, abc_id_v1,
        "in a genuine tie the actually-renamed abd mints a fresh id too — \
         fail-safe over a possibly-wrong guess"
    );

    assert!(
        out_v2.edges.iter().all(|e| e.label() != "renamed-to"),
        "an ambiguous tie must never mint a renamed-to edge for either candidate"
    );

    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: out_v2.nodes,
            edges: out_v2.edges,
        })
        .await
        .expect("apply v2");
}

/// Regression for the DuplicateNodeId FE-lane blocker: ingesting a REAL
/// multi-declaration Rust file (this workspace's own
/// `crates/hylla-model/src/artifact.rs`, copied byte-for-byte into the
/// fixture dir) must never raise `BuildError::DuplicateNodeId` and must mint
/// a DISTINCT primary id for every declaration — including the
/// struct, inherent impl and trait impl of one type (`struct ArtifactRef` and
/// `impl ArtifactRef` share the name `ArtifactRef`) and the `mod tests` block's repeated
/// `#[test]` attributes (byte-for-byte identical siblings).
#[tokio::test]
async fn builder_code_real_multi_decl_file_mints_unique_ids_for_every_declaration() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/artifact-fixture", "main").unwrap();
    let dir = TempDir::new().unwrap();

    let source = std::fs::read_to_string(
        hylla_config::source_root::test_workspace_root()
            .expect("runtime workspace")
            .join("crates/hylla-model/src/artifact.rs"),
    )
    .expect("read the real artifact.rs fixture source");
    let path = write_fixture(&dir, &source);
    let parsed = FileParser::new().parse_file(&path).unwrap();

    let out = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(1), &parsed)
        .await
        .expect("a real multi-declaration file must never raise DuplicateNodeId");

    let unique_ids: std::collections::HashSet<_> =
        out.nodes.iter().map(|n| n.core.id.clone()).collect();
    assert_eq!(
        unique_ids.len(),
        out.nodes.len(),
        "every node minted for this file must resolve a distinct primary id"
    );

    // The struct and its inherent impl share the name `ArtifactRef`; the
    // trait impl is named `<ArtifactRef as fmt::Display>`. All three resolve
    // DISTINCT ids.
    let named = |kind: &str, name: &str| {
        out.nodes
            .iter()
            .find(|n| n.core.kind.as_str() == kind && n.core.name.as_str() == name)
            .unwrap_or_else(|| panic!("{kind} {name:?} present"))
            .core
            .id
            .clone()
    };
    let trio: std::collections::HashSet<_> = [
        named("code.struct_item", "ArtifactRef"),
        named("code.impl_item", "ArtifactRef"),
        named("code.impl_item", "<ArtifactRef as fmt::Display>"),
    ]
    .into_iter()
    .collect();
    assert_eq!(
        trio.len(),
        3,
        "struct ArtifactRef / impl ArtifactRef / impl Display for ArtifactRef must not collide"
    );

    storage
        .apply(ChangeSet {
            scope: Scope::Artifact(artifact),
            evict_file_paths: Vec::new(),
            nodes: out.nodes,
            edges: out.edges,
        })
        .await
        .expect("apply must accept the whole real-file build output");
}

/// Content is stored ONCE at the builder seam (DL-348 item 7): a node with
/// pieces below it carries no bytes of its own, a leaf carries the EXACT
/// source slice of its locator range, and concatenating the leaves in offset
/// order rebuilds the file byte-for-byte. The build still applies
/// (`Node::validate` accepts both shapes). Identity is untouched: re-ingest of
/// the same source keeps the same ids (covered elsewhere).
#[tokio::test]
async fn builder_code_file_and_decl_nodes_carry_exact_source_content() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/content", "main").unwrap();
    let dir = TempDir::new().unwrap();

    let src = "fn foo() -> i32 {\n    1\n}\n\nimpl Foo {\n    fn method(&self) {}\n}\n";
    let path = write_fixture(&dir, src);
    let parsed = FileParser::new().parse_file(&path).unwrap();
    let mut out = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(1), &parsed)
        .await
        .expect("build");
    // The production pass, run where ingest runs it: after every piece exists.
    hylla_ingest::builder::code::strip_container_content(&mut out.nodes, &out.edges);

    let file_node = out
        .nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "file.Source")
        .expect("file node present");
    assert_eq!(
        file_node.core.content, None,
        "the file's bytes live in its pieces, not a second copy on the holder"
    );
    let file_locator = file_node
        .core
        .locator
        .as_ref()
        .expect("the holder addresses its own whole-file region");
    assert_eq!(
        (file_locator.start_byte, file_locator.end_byte),
        (0, src.len() as u64),
        "the holder's region is the whole file"
    );

    // A node with pieces below it holds none of their bytes; a leaf holds the
    // exact slice of its own locator range, and the leaves rebuild the file.
    let has_piece = |id: &hylla_model::NodeId| {
        out.edges
            .iter()
            .any(|e| e.label() == "contains" && e.span.is_some() && &e.from == id)
    };
    let mut leaves: Vec<(usize, &str)> = Vec::new();
    for node in &out.nodes {
        // A marker is not a piece of the text; it is asserted separately.
        if is_tier2(node) {
            continue;
        }
        let Some(loc) = &node.core.locator else {
            continue;
        };
        let (start, end) = (loc.start_byte as usize, loc.end_byte as usize);
        if has_piece(&node.core.id) {
            assert_eq!(
                node.core.content,
                None,
                "container {:?} keeps a copy of its pieces' bytes",
                node.core.name.as_str()
            );
            continue;
        }
        assert_eq!(
            node.core.content.as_deref(),
            Some(&src[start..end]),
            "leaf {:?} content == exact source slice",
            node.core.name.as_str()
        );
        leaves.push((start, &src[start..end]));
    }
    leaves.sort_by_key(|(start, _)| *start);
    assert!(leaves.len() >= 3, "fn foo + impl Foo + method all located");
    assert_eq!(
        leaves.iter().map(|(_, text)| *text).collect::<String>(),
        src,
        "the leaves in offset order rebuild the file"
    );

    // Applies cleanly — validate() accepts the populated content field.
    storage
        .apply(ChangeSet {
            scope: Scope::Artifact(artifact),
            evict_file_paths: Vec::new(),
            nodes: out.nodes,
            edges: out.edges,
        })
        .await
        .expect("apply accepts content-bearing nodes");
}

/// The `fn work` decl id for the tier-2 fixtures below.
fn fn_decl_id(nodes: &[Node], name: &str) -> NodeId {
    foo_decl_id_named(nodes, name)
}

/// S2b acceptance (1,2,3): ingesting a Rust fn with `File::open` + `drop`
/// mints `code.ResourceAcquisition` + `code.ResourceRelease` tier-2 nodes,
/// each with an EXTRACTED `annotates` edge to its enclosing FUNCTION node,
/// each holding NO bytes of its own — its locator range lies inside the
/// function's, which is where those bytes are stored (DL-348 item 7) — and NO
/// INFERRED/`imports`/`renamed-to` edge ever touches a tier-2 node.
#[tokio::test]
async fn builder_code_tier2_sites_emit_nodes_with_extracted_containment_and_no_inferred_edges() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/tier2", "main").unwrap();
    let dir = TempDir::new().unwrap();

    // Bare expression-statement sites (no `let` binding, which bage emits as
    // its own decl block) => the innermost enclosing decl is the FUNCTION.
    let src = "use std::fs::File;\nfn work() {\n    File::open(\"x\").ok();\n    drop(0);\n}\n";
    let path = write_fixture(&dir, src);
    let parsed = FileParser::new().parse_file(&path).unwrap();
    let out = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(1), &parsed)
        .await
        .expect("build");

    let work_id = fn_decl_id(&out.nodes, "work");
    let work_range = out
        .nodes
        .iter()
        .find(|n| n.core.id == work_id)
        .unwrap()
        .core
        .locator
        .as_ref()
        .map(|l| (l.start_byte, l.end_byte))
        .expect("fn work is located");

    let acq = out
        .nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "code.ResourceAcquisition")
        .expect("File::open -> code.ResourceAcquisition node");
    let rel = out
        .nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "code.ResourceRelease")
        .expect("drop(f) -> code.ResourceRelease node");

    // Stored once: the marker points at bytes the function holds and keeps no
    // copy of them.
    for site in [acq, rel] {
        assert_eq!(
            site.core.content, None,
            "tier-2 marker keeps a copy of bytes its enclosing decl holds"
        );
        let range = site
            .core
            .locator
            .as_ref()
            .map(|l| (l.start_byte, l.end_byte))
            .expect("tier-2 marker is located");
        assert!(
            range.0 >= work_range.0 && range.1 <= work_range.1,
            "tier-2 range {range:?} must lie inside the parent decl range {work_range:?}"
        );
        assert!(
            !out.edges
                .iter()
                .any(|e| e.label() == "contains" && e.to == site.core.id),
            "a marker is not a piece: it must not be a `contains` child"
        );
        // EXTRACTED `annotates` edge to the enclosing FUNCTION node.
        let annotates = out
            .edges
            .iter()
            .find(|e| e.label() == "annotates" && e.from == site.core.id)
            .expect("annotates edge out of the tier-2 node");
        assert_eq!(annotates.to, work_id, "annotates the enclosing function");
        assert_eq!(
            annotates.confidence_tier,
            hylla_model::ConfidenceTier::Extracted
        );
    }

    // No INFERRED edge and no imports/renamed-to edge ever touches a tier-2
    // node (three-tier sourcing: only tier-1 decls source those).
    let tier2_ids: std::collections::HashSet<NodeId> = out
        .nodes
        .iter()
        .filter(|n| is_tier2(n))
        .map(|n| n.core.id.clone())
        .collect();
    assert_eq!(tier2_ids.len(), 2, "exactly the two resource-site nodes");
    for e in &out.edges {
        let touches = tier2_ids.contains(&e.from) || tier2_ids.contains(&e.to);
        if touches {
            assert_eq!(
                e.confidence_tier,
                hylla_model::ConfidenceTier::Extracted,
                "no INFERRED edge on a tier-2 node: {e:?}"
            );
            assert!(
                e.label() != "imports" && e.label() != "renamed-to",
                "no imports/renamed-to edge on a tier-2 node: {e:?}"
            );
        }
    }

    storage
        .apply(ChangeSet {
            scope: Scope::Artifact(artifact),
            evict_file_paths: Vec::new(),
            nodes: out.nodes,
            edges: out.edges,
        })
        .await
        .expect("apply accepts tier-2 nodes/edges");
}

/// S2b acceptance (7, in-crate seam proxy): every emitted `code.<Family>`
/// tier-2 node's subtype is EXACTLY one of the frozen substrate taxonomy. The
/// end-to-end eligibility assert lives in `hylla-enrich`.
#[tokio::test]
async fn builder_code_tier2_node_kinds_match_the_enrichment_substrate_taxonomy() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/tier2-kinds", "main").unwrap();
    let dir = TempDir::new().unwrap();

    let src = "use std::fs::File;\nfn work() {\n    File::open(\"x\").ok();\n    drop(0);\n    return;\n}\n";
    let path = write_fixture(&dir, src);
    let parsed = FileParser::new().parse_file(&path).unwrap();
    let out = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(1), &parsed)
        .await
        .expect("build");

    let tier2: Vec<&Node> = out.nodes.iter().filter(|n| is_tier2(n)).collect();
    assert!(!tier2.is_empty(), "fixture must produce tier-2 nodes");
    for n in &tier2 {
        assert!(
            TIER2_SUBSTRATE_SUBTYPES.contains(&subtype(n.core.kind.as_str())),
            "emitted kind {:?} must be a substrate subtype the policy denylists",
            n.core.kind.as_str()
        );
        assert!(
            !n.core.name.as_str().is_empty(),
            "tier-2 node name never empty"
        );
    }
}

/// S2b acceptance (6): two byte-identical sibling `drop()` calls in one
/// function get DISTINCT tier-2 ids (intra-parent ordinal disambiguates), and
/// the whole build has no duplicate node id.
#[tokio::test]
async fn builder_code_identical_sibling_sites_get_distinct_ids() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/tier2-siblings", "main").unwrap();
    let dir = TempDir::new().unwrap();

    let src = "fn work() {\n    let a = 1;\n    let b = 2;\n    drop(a);\n    drop(b);\n}\n";
    let path = write_fixture(&dir, src);
    let parsed = FileParser::new().parse_file(&path).unwrap();
    let out = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(1), &parsed)
        .await
        .expect("build");

    let releases: Vec<&Node> = out
        .nodes
        .iter()
        .filter(|n| n.core.kind.as_str() == "code.ResourceRelease")
        .collect();
    assert_eq!(releases.len(), 2, "two drop() calls -> two release sites");
    assert_ne!(
        releases[0].core.id, releases[1].core.id,
        "identical sibling sites must resolve DISTINCT ids"
    );

    // Applies cleanly (the whole-output DuplicateNodeId guard passed).
    storage
        .apply(ChangeSet {
            scope: Scope::Artifact(artifact),
            evict_file_paths: Vec::new(),
            nodes: out.nodes,
            edges: out.edges,
        })
        .await
        .expect("apply accepts distinct sibling tier-2 nodes");
}

/// S2b acceptance (4): a forward-only re-ingest of the same source closes the
/// prior tier-2 windows and mints fresh at the new snapshot — deterministic
/// disposable ids keep the SAME identity triple, so `apply` upserts (no
/// `DuplicateNodeId`), and the tier-2 node still resolves at HEAD.
#[tokio::test]
async fn builder_code_tier2_forward_only_reingest_closes_windows_and_mints_fresh() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/tier2-reingest", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let dir = TempDir::new().unwrap();

    let src = "fn work() {\n    let f = 1;\n    drop(f);\n}\n";
    let path = write_fixture(&dir, src);
    let parsed = FileParser::new().parse_file(&path).unwrap();

    let out_v1 = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(1), &parsed)
        .await
        .expect("build v1");
    let rel_id_v1 = out_v1
        .nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "code.ResourceRelease")
        .expect("release node v1")
        .core
        .id
        .clone();
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: out_v1.nodes,
            edges: out_v1.edges,
        })
        .await
        .expect("apply v1");

    let out_v2 = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(2), &parsed)
        .await
        .expect("build v2 — deterministic ids, never DuplicateNodeId");
    let rel_id_v2 = out_v2
        .nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "code.ResourceRelease")
        .expect("release node v2")
        .core
        .id
        .clone();
    assert_eq!(
        rel_id_v1, rel_id_v2,
        "a disposable tier-2 id is deterministic across re-ingest (same identity triple)"
    );
    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: Vec::new(),
            nodes: out_v2.nodes,
            edges: out_v2.edges,
        })
        .await
        .expect("apply v2 upserts the tier-2 node, closing v1's window");

    let head = storage
        .get_node(&scope, &rel_id_v1)
        .await
        .expect("tier-2 node still resolves at HEAD after re-ingest");
    assert_eq!(head.core.kind.as_str(), "code.ResourceRelease");
}

/// Writes `content` to `name` inside `dir`, for fixtures whose language is not
/// Rust.
fn write_named(dir: &TempDir, name: &str, content: &str) -> Utf8PathBuf {
    let path = Utf8PathBuf::from_path_buf(dir.path().join(name)).expect("utf8 path");
    std::fs::write(&path, content).expect("write fixture");
    path
}

/// Builds `path` at `version` against `storage`, applies it, and returns the
/// decl nodes (`code.*` kinds with a locator) the build minted.
async fn build_and_apply(
    storage: &SqliteStorage,
    artifact: &ArtifactRef,
    version: i64,
    path: &Utf8PathBuf,
) -> Vec<Node> {
    let parsed = FileParser::new().parse_file(path).unwrap();
    if matches!(parsed.lang.name(), "c" | "cpp") {
        let kinds: std::collections::BTreeSet<_> = parsed
            .blocks
            .iter()
            .map(|block| block.kind.as_str())
            .collect();
        println!(
            "fixture producer kinds language={} kinds={kinds:?}",
            parsed.lang.name()
        );
    }
    let out = CodeBuilder::new(
        &base(storage, artifact).await,
        &fixture_rules(parsed.lang.name()),
    )
    .build_file(artifact, Snapshot::new(version), &parsed)
    .await
    .unwrap_or_else(|e| panic!("build v{version}: {e}"));
    let decls: Vec<Node> = out
        .nodes
        .iter()
        .filter(|n| n.core.kind.as_str().starts_with("code.") && !is_tier2(n))
        .filter(|n| n.core.kind.as_str() != "code.interstitial")
        .cloned()
        .collect();
    storage
        .apply(ChangeSet {
            scope: Scope::Artifact(artifact.clone()),
            evict_file_paths: Vec::new(),
            nodes: out.nodes,
            edges: out.edges,
        })
        .await
        .unwrap_or_else(|e| panic!("apply v{version}: {e}"));
    decls
}

fn id_of(decls: &[Node], kind: &str, name: &str) -> NodeId {
    decls
        .iter()
        .find(|n| n.core.kind.as_str() == kind && n.core.name.as_str() == name)
        .unwrap_or_else(|| panic!("{kind} {name} present in {decls:#?}"))
        .core
        .id
        .clone()
}

fn assert_distinct_ids(decls: &[Node]) {
    let ids: std::collections::HashSet<_> = decls.iter().map(|n| &n.core.id).collect();
    assert_eq!(
        ids.len(),
        decls.len(),
        "every decl has its own id: {decls:#?}"
    );
}

/// An unchanged block keeps the slug it was recorded under, and that slug is
/// not the one its CURRENT name would mint first. A new sibling whose name
/// dedupes onto that held slug must step past it rather than collide: v1 has
/// `struct foo` (slug `foo`) and `int foo()` (slug `foo-2`); v2 drops the
/// struct, keeps the function byte for byte, and adds `enum foo`.
#[tokio::test]
async fn builder_code_new_block_never_takes_a_slug_an_unchanged_sibling_holds() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/held-slug", "main").unwrap();
    let dir = TempDir::new().unwrap();

    let v1 = write_named(
        &dir,
        "x.c",
        "struct foo {\n  int a;\n};\n\nint foo(void) {\n  return 1;\n}\n",
    );
    let decls_v1 = build_and_apply(&storage, &artifact, 1, &v1).await;
    let fn_id_v1 = id_of(&decls_v1, "code.function_definition", "foo");

    let v2 = write_named(
        &dir,
        "x.c",
        "int foo(void) {\n  return 1;\n}\n\nenum foo {\n  FOO_A\n};\n",
    );
    let decls_v2 = build_and_apply(&storage, &artifact, 2, &v2).await;
    assert_distinct_ids(&decls_v2);
    assert_eq!(
        id_of(&decls_v2, "code.function_definition", "foo"),
        fn_id_v1,
        "the unchanged function keeps its recorded id"
    );
    assert_ne!(id_of(&decls_v2, "code.enum_specifier", "foo"), fn_id_v1);
}

/// Reusing a closed name must not take the renamed declaration's new identity.
#[tokio::test]
async fn builder_code_new_block_named_like_a_renamed_siblings_old_name_gets_its_own_id() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/held-rename", "main").unwrap();
    let dir = TempDir::new().unwrap();

    let v1 = write_fixture(&dir, "fn foo() -> i32 {\n    1\n}\n");
    let foo_id = id_of(
        &build_and_apply(&storage, &artifact, 1, &v1).await,
        "code.function_item",
        "foo",
    );

    let v2 = write_fixture(&dir, "fn bar() -> i32 {\n    1\n}\n");
    let decls_v2 = build_and_apply(&storage, &artifact, 2, &v2).await;
    let bar_id = id_of(&decls_v2, "code.function_item", "bar");
    assert_ne!(bar_id, foo_id);

    let v3 = write_fixture(&dir, "fn bar() -> i32 {\n    1\n}\n\nstruct foo;\n");
    let decls_v3 = build_and_apply(&storage, &artifact, 3, &v3).await;
    assert_distinct_ids(&decls_v3);
    assert_eq!(
        id_of(&decls_v3, "code.function_item", "bar"),
        bar_id,
        "the unchanged renamed block keeps its current-name id"
    );
    assert_eq!(id_of(&decls_v3, "code.struct_item", "foo"), foo_id);
    assert_ne!(id_of(&decls_v3, "code.struct_item", "foo"), bar_id);
}

/// A renamed declaration frees its old name for a sibling of another kind.
#[tokio::test]
async fn builder_code_fresh_block_can_use_a_name_a_rename_frees_in_the_same_ingest() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/claimed-slug", "main").unwrap();
    let dir = TempDir::new().unwrap();

    let v1 = write_fixture(&dir, "fn foo() -> i32 {\n    1\n}\n");
    let foo_id = id_of(
        &build_and_apply(&storage, &artifact, 1, &v1).await,
        "code.function_item",
        "foo",
    );

    let v2 = write_fixture(&dir, "struct foo;\n\nfn bar() -> i32 {\n    2\n}\n");
    let decls_v2 = build_and_apply(&storage, &artifact, 2, &v2).await;
    assert_distinct_ids(&decls_v2);
    assert_ne!(id_of(&decls_v2, "code.function_item", "bar"), foo_id);
    assert_eq!(id_of(&decls_v2, "code.struct_item", "foo"), foo_id);
}

/// A name holding `/` or `%` never splits its id: below its parent, every decl
/// id is exactly ONE segment, and that segment unescapes to the node's name
/// (plus any dedup suffix). Real names from C++ and TypeScript.
#[tokio::test]
async fn builder_code_a_slash_inside_a_name_stays_inside_one_id_segment() {
    let artifact = ArtifactRef::new("github.com/me/slash-names", "main").unwrap();
    let dir = TempDir::new().unwrap();
    let cpp = write_named(
        &dir,
        "frac.cpp",
        "struct Frac {\n  int n;\n  Frac operator/(Frac b) const { return b; }\n  \
         Frac &operator/=(Frac b) { return *this; }\n  int operator%(int m) const { return n % m; }\n};\n\n\
         template <int N> struct Box { int v = N; };\n\ntemplate <> struct Box<4 / 2> { int v = 7; };\n",
    );
    let ts = write_named(
        &dir,
        "shapes.ts",
        "export class Box {\n  ['a/b'](): number {\n    return 1;\n  }\n  '/'(): number {\n    return 2;\n  }\n  \
         '//'(): number {\n    return 3;\n  }\n  'x%2Fy'(): number {\n    return 4;\n  }\n}\n\n\
         declare module \"pkg/sub\" {\n  export function helper(): void;\n}\n",
    );

    let mut named_with_slash = 0;
    for path in [&cpp, &ts] {
        let storage = store().await;
        let parsed = FileParser::new().parse_file(path).unwrap();
        let kinds: std::collections::BTreeSet<_> = parsed
            .blocks
            .iter()
            .map(|block| block.kind.as_str())
            .collect();
        println!(
            "fixture producer kinds language={} kinds={kinds:?}",
            parsed.lang.name()
        );
        let out = CodeBuilder::new(
            &base(&storage, &artifact).await,
            &fixture_rules(parsed.lang.name()),
        )
        .build_file(&artifact, Snapshot::new(1), &parsed)
        .await
        .unwrap_or_else(|e| panic!("{path}: {e}"));
        let names: std::collections::HashMap<&NodeId, &str> = out
            .nodes
            .iter()
            .map(|n| (&n.core.id, n.core.name.as_str()))
            .collect();
        for edge in out.edges.iter().filter(|e| e.label() == "contains") {
            let name = names[&edge.to];
            if edge.to.as_str().contains("#interstitial") {
                continue;
            }
            let below = edge
                .to
                .as_str()
                .strip_prefix(&format!("{}/", edge.from))
                .unwrap_or_else(|| panic!("{} is not below {}", edge.to, edge.from));
            assert!(
                !below.contains('/'),
                "{name:?} split its id into several segments: {below:?}"
            );
            let decoded = hylla_model::unescape_name_segment(below)
                .unwrap_or_else(|| panic!("{below:?} is not a well-formed escaped segment"));
            assert_eq!(
                hylla_model::escape_name_segment(&decoded),
                below,
                "escaping is reversible"
            );
            assert!(
                decoded == name || decoded.starts_with(&format!("{name}-")),
                "segment {below:?} decodes to {decoded:?}, not the name {name:?}"
            );
            named_with_slash += usize::from(name.contains('/'));
        }
    }
    assert!(
        named_with_slash >= 5,
        "the fixture must actually put names holding '/' through the builder: {named_with_slash}"
    );
}

/// bage names an inherent impl by its type and a trait impl `<Type as Trait>`,
/// so one type's inherent impl and two trait impls, each holding a method `m`,
/// resolve to distinct ids, and a trait impl's id segment reads back as its
/// name verbatim.
#[tokio::test]
async fn builder_code_inherent_and_trait_impls_of_one_type_get_distinct_ids() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/impl-names", "main").unwrap();
    let dir = TempDir::new().unwrap();
    let path = write_fixture(
        &dir,
        "struct S;\n\nimpl S {\n    fn m(&self) {}\n}\n\nimpl Foo for S {\n    fn m(&self) {}\n}\n\n\
         impl Bar for S {\n    fn m(&self) {}\n}\n",
    );
    let decls = build_and_apply(&storage, &artifact, 1, &path).await;
    assert_distinct_ids(&decls);

    let inherent = id_of(&decls, "code.impl_item", "S");
    let foo = id_of(&decls, "code.impl_item", "<S as Foo>");
    let bar = id_of(&decls, "code.impl_item", "<S as Bar>");
    assert_ne!(inherent, foo);
    assert_ne!(foo, bar);
    assert_ne!(id_of(&decls, "code.struct_item", "S"), inherent);

    let segment = foo.as_str().rsplit('/').next().unwrap();
    assert_eq!(segment, "<S as Foo>");
    assert_eq!(
        hylla_model::unescape_name_segment(segment).as_deref(),
        Some("<S as Foo>")
    );

    let methods: Vec<&NodeId> = decls
        .iter()
        .filter(|n| n.core.kind.as_str() == "code.function_item" && n.core.name.as_str() == "m")
        .map(|n| &n.core.id)
        .collect();
    assert_eq!(methods.len(), 3, "one `m` per impl: {decls:#?}");
    assert!(
        methods
            .iter()
            .any(|id| id.as_str().ends_with("/<S as Foo>/m")),
        "Foo's `m` sits under its impl's segment: {methods:?}"
    );
}

/// S2b acceptance (5): a file with NO tier-2 sites (only a plain decl) mints
/// ZERO tier-2 nodes — ingest is byte-identical to before this unit.
#[tokio::test]
async fn builder_code_file_with_no_tier2_sites_mints_no_substrate_nodes() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/no-tier2", "main").unwrap();
    let dir = TempDir::new().unwrap();

    let path = write_fixture(&dir, "fn foo() -> i32 {\n    1\n}\n");
    let parsed = FileParser::new().parse_file(&path).unwrap();
    let out = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(1), &parsed)
        .await
        .expect("build");

    assert!(
        out.nodes.iter().all(|n| !is_tier2(n)),
        "a file with no resource/control-flow sites mints no tier-2 nodes"
    );
}

fn code_own_key_node<'a>(nodes: &'a [Node], kind: &str, name: &str) -> &'a Node {
    let matches: Vec<_> = nodes
        .iter()
        .filter(|node| node.core.kind.as_str() == kind && node.core.name.as_str() == name)
        .collect();
    assert_eq!(matches.len(), 1, "one {kind} {name}: {nodes:#?}");
    matches[0]
}

// Seed classes are the fixture's contract, not evidence of a user's settings.
fn code_own_key_seed_class(language: &str, class: &str, kind: &str) {
    let seed: serde_json::Value = serde_json::from_str(include_str!(
        "../../hylla-settings/seed/unit_kind_rules.json"
    ))
    .expect("valid unit-rule seed");
    assert!(
        seed[language][class]
            .as_array()
            .expect("seed class array")
            .iter()
            .any(|value| value.as_str() == Some(kind)),
        "fixture requires seed {language}.{class} to include {kind}"
    );
}

// Spell retained spans independently; neither locators nor stored content are an oracle.
fn code_own_key_retained(spans: &[&[u8]]) -> OwnContentFingerprint {
    let mut framed = b"hylla:container-own-spans:1\0".to_vec();
    for span in spans {
        framed.extend_from_slice(&(span.len() as u64).to_le_bytes());
        framed.extend_from_slice(span);
    }
    OwnContentFingerprint::from_unit_bytes(&framed)
}

async fn code_own_key_build(path: &str, source: &str) -> hylla_ingest::builder::BuildOutput {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/code-own-key", "main").unwrap();
    let parsed = FileParser::new()
        .parse_bytes(camino::Utf8Path::new(path), source.as_bytes())
        .expect("real parser accepts fixture");
    CodeBuilder::new(
        &base(&storage, &artifact).await,
        &fixture_rules(parsed.lang.name()),
    )
    .build_file(&artifact, Snapshot::new(1), &parsed)
    .await
    .expect("real code builder accepts fixture")
}

#[tokio::test]
async fn code_own_key_supplied_class_override_changes_same_bytes() {
    use hylla_model::{UnitClass, UnitRules};
    let source = "class Box:\n    def run(self):\n        return 1\n";
    let parsed = FileParser::new()
        .parse_bytes(camino::Utf8Path::new("box.py"), source.as_bytes())
        .unwrap();
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/class-override", "main").unwrap();
    let reader = base(&storage, &artifact).await;
    let seeded = fixture_rules("python");
    let mut keys = Vec::new();
    for class in [UnitClass::Unit, UnitClass::Container] {
        let rules = UnitRules::new(
            "python",
            seeded.iter().map(|(kind, original)| {
                (
                    kind.to_owned(),
                    if kind == "class_definition" {
                        class
                    } else {
                        original
                    },
                )
            }),
        )
        .unwrap();
        let out = CodeBuilder::new(&reader, &rules)
            .build_file(&artifact, Snapshot::new(1), &parsed)
            .await
            .unwrap();
        let key = code_own_key_node(&out.nodes, "code.class_definition", "Box")
            .core
            .own_content_fingerprint
            .clone()
            .unwrap();
        let expected = if class == UnitClass::Unit {
            OwnContentFingerprint::from_unit_bytes(
                b"class Box:\n    def run(self):\n        return 1",
            )
        } else {
            code_own_key_retained(&[b"class Box:\n    ", b""])
        };
        assert_eq!(key, expected);
        keys.push(key);
    }
    assert_ne!(keys[0], keys[1]);
}

#[tokio::test]
async fn code_own_key_mismatch_and_undeclared_kind_are_typed() {
    use hylla_ingest::builder::code::BuildError;
    use hylla_model::{UnitClass, UnitRuleError, UnitRules};
    let parsed = FileParser::new()
        .parse_bytes(camino::Utf8Path::new("lib.rs"), b"fn f() {}\n")
        .unwrap();
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/rule-refusal", "main").unwrap();
    let reader = base(&storage, &artifact).await;
    let mismatch = fixture_rules("python");
    assert!(
        matches!(CodeBuilder::new(&reader, &mismatch).build_file(&artifact, Snapshot::new(1), &parsed).await,
        Err(BuildError::LanguageMismatch { declared, parsed }) if declared == "python" && parsed == "rust")
    );
    let missing = UnitRules::new("rust", [("file.Source".into(), UnitClass::Container)]).unwrap();
    assert!(
        matches!(CodeBuilder::new(&reader, &missing).build_file(&artifact, Snapshot::new(1), &parsed).await,
        Err(BuildError::UnitRule(UnitRuleError::UndeclaredKind { language, kind }))
            if language == "rust" && kind == "function_item")
    );
}

#[tokio::test]
async fn code_own_key_unavailable_exact_source_stays_unknown() {
    let mut parsed = FileParser::new()
        .parse_bytes(camino::Utf8Path::new("lib.rs"), b"fn f() {}\n")
        .unwrap();
    parsed.content = None;
    parsed.locator = None;
    for block in &mut parsed.blocks {
        block.content = None;
    }
    for gap in &mut parsed.gaps {
        gap.content = None;
    }
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/unknown-source", "main").unwrap();
    let out = CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
        .build_file(&artifact, Snapshot::new(1), &parsed)
        .await
        .unwrap();
    for node in out
        .nodes
        .iter()
        .filter(|n| n.core.kind.as_str() != hylla_model::SLOT_ANCHOR_KIND)
    {
        assert_eq!(
            node.core.own_content_fingerprint, None,
            "{}",
            node.core.kind
        );
    }
}

#[tokio::test]
async fn code_own_key_invalid_range_is_typed() {
    use hylla_ingest::builder::code::BuildError;
    let mut parsed = FileParser::new()
        .parse_bytes(camino::Utf8Path::new("lib.rs"), b"fn f() {}\n")
        .unwrap();
    parsed.blocks[0].locator.end_byte = 1000;
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/invalid-range", "main").unwrap();
    assert!(matches!(
        CodeBuilder::new(&base(&storage, &artifact).await, &fixture_rules("rust"))
            .build_file(&artifact, Snapshot::new(1), &parsed)
            .await,
        Err(BuildError::OwnershipRange { .. })
    ));
}

#[tokio::test]
async fn code_own_key_container_crosses_graph_only_wrapper_and_stops_at_unit() {
    use hylla_model::{UnitClass, UnitRules};
    let source = "class Outer:\n    class Inner:\n        def run(self):\n            def nested():\n                pass\n            return 1\n";
    let mut parsed = FileParser::new()
        .parse_bytes(camino::Utf8Path::new("box.py"), source.as_bytes())
        .unwrap();
    let wrapper = parsed
        .blocks
        .iter_mut()
        .find(|b| b.name == "Inner")
        .unwrap();
    wrapper.kind = "fixture_wrapper".into();
    let seed = fixture_rules("python");
    let rules = UnitRules::new(
        "python",
        seed.iter()
            .map(|(k, c)| (k.to_owned(), c))
            .chain([("fixture_wrapper".into(), UnitClass::GraphOnly)]),
    )
    .unwrap();
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/wrapper-boundary", "main").unwrap();
    let out = CodeBuilder::new(&base(&storage, &artifact).await, &rules)
        .build_file(&artifact, Snapshot::new(1), &parsed)
        .await
        .unwrap();
    let outer = code_own_key_node(&out.nodes, "code.class_definition", "Outer");
    assert_eq!(
        outer.core.own_content_fingerprint,
        Some(code_own_key_retained(&[
            b"class Outer:\n    class Inner:\n        ",
            b""
        ]))
    );
    let run = code_own_key_node(&out.nodes, "code.function_definition", "run");
    assert_eq!(run.core.own_content_fingerprint,
        Some(OwnContentFingerprint::from_unit_bytes(b"def run(self):\n            def nested():\n                pass\n            return 1")));
    let wrapper = code_own_key_node(&out.nodes, "code.fixture_wrapper", "Inner");
    assert_eq!(wrapper.core.own_content_fingerprint,
        Some(OwnContentFingerprint::from_unit_bytes(b"class Inner:\n        def run(self):\n            def nested():\n                pass\n            return 1")));
}

// Undecorated fixtures isolate own keys from attachment-policy prerequisites.
async fn code_own_key_python(
    source: &str,
    retained_prefix: &[u8],
    method_bytes: &[u8],
) -> (OwnContentFingerprint, OwnContentFingerprint) {
    code_own_key_seed_class("python", "container", "class_definition");
    code_own_key_seed_class("python", "unit", "function_definition");
    let out = code_own_key_build("box.py", source).await;
    let owner = code_own_key_node(&out.nodes, "code.class_definition", "Box");
    let method = code_own_key_node(&out.nodes, "code.function_definition", "run");
    let expected_class = code_own_key_retained(&[retained_prefix, b""]);
    let expected_method = OwnContentFingerprint::from_unit_bytes(method_bytes);
    assert_eq!(
        owner.core.own_content_fingerprint.as_ref(),
        Some(&expected_class),
        "class owns its header and indentation, excluding its method"
    );
    assert_eq!(
        method.core.own_content_fingerprint.as_ref(),
        Some(&expected_method),
        "method owns its complete undecorated declaration"
    );
    assert!(out.edges.iter().any(|edge| edge.label() == "contains"
        && edge.from == owner.core.id
        && edge.to == method.core.id));
    (
        owner
            .core
            .own_content_fingerprint
            .clone()
            .expect("known class key"),
        method
            .core
            .own_content_fingerprint
            .clone()
            .expect("known method key"),
    )
}

#[tokio::test]
async fn code_own_key_python_method_body_resize_preserves_class_key() {
    let before = code_own_key_python(
        "class Box:\n    def run(self):\n        return 1\n",
        b"class Box:\n    ",
        b"def run(self):\n        return 1",
    )
    .await;
    let after = code_own_key_python(
        "class Box:\n    def run(self):\n        value = 12345\n        return value\n",
        b"class Box:\n    ",
        b"def run(self):\n        value = 12345\n        return value",
    )
    .await;
    assert_eq!(before.0, after.0, "method size is not class-owned content");
    assert_ne!(before.1, after.1, "method body edits change the method key");
}

#[tokio::test]
async fn code_own_key_python_same_size_method_edit_changes_only_method_key() {
    let before = code_own_key_python(
        "class Box:\n    def run(self):\n        return 1\n",
        b"class Box:\n    ",
        b"def run(self):\n        return 1",
    )
    .await;
    let after = code_own_key_python(
        "class Box:\n    def run(self):\n        return 2\n",
        b"class Box:\n    ",
        b"def run(self):\n        return 2",
    )
    .await;
    assert_eq!(
        before.0, after.0,
        "method bytes are not class-owned content"
    );
    assert_ne!(
        before.1, after.1,
        "equal length does not mean equal method content"
    );
}

#[tokio::test]
async fn code_own_key_python_parent_syntax_edit_changes_class_key() {
    let before = code_own_key_python(
        "class Box:\n    def run(self):\n        return 1\n",
        b"class Box:\n    ",
        b"def run(self):\n        return 1",
    )
    .await;
    let after = code_own_key_python(
        "class Box(Base):\n    def run(self):\n        return 1\n",
        b"class Box(Base):\n    ",
        b"def run(self):\n        return 1",
    )
    .await;
    assert_ne!(before.0, after.0, "the class owns its base-list syntax");
    assert_eq!(
        before.1, after.1,
        "class syntax is not method-owned content"
    );
}

const CODE_OWN_KEY_RUST: &str = "fn outer() {\n    let file = File::open(\"x\").ok();\n    fn inner() { drop(0); }\n    drop(file);\n}";

async fn code_own_key_rust(source: &str) -> hylla_ingest::builder::BuildOutput {
    code_own_key_seed_class("rust", "unit", "function_item");
    code_own_key_seed_class("rust", "graph_only", "let_declaration");
    let out = code_own_key_build("lib.rs", source).await;
    let outer = code_own_key_node(&out.nodes, "code.function_item", "outer");
    let inner = code_own_key_node(&out.nodes, "code.function_item", "inner");
    assert!(out.edges.iter().any(|edge| edge.label() == "contains"
        && edge.from == outer.core.id
        && edge.to == inner.core.id));
    let statement = out
        .nodes
        .iter()
        .find(|node| node.core.kind.as_str() == "code.let_declaration")
        .expect("let declaration is a parsed graph piece");
    assert!(out.edges.iter().any(|edge| edge.label() == "contains"
        && edge.from == outer.core.id
        && edge.to == statement.core.id));
    let acquisition = out
        .nodes
        .iter()
        .find(|node| node.core.kind.as_str() == "code.ResourceAcquisition")
        .expect("real parser emits the acquisition annotation");
    assert!(out.edges.iter().any(|edge| edge.label() == "annotates"
        && edge.from == acquisition.core.id
        && edge.to == statement.core.id));
    let site = acquisition.core.locator.as_ref().expect("site range");
    let piece = statement.core.locator.as_ref().expect("statement range");
    assert!(piece.start_byte <= site.start_byte && site.end_byte <= piece.end_byte);
    out
}

#[tokio::test]
async fn code_own_key_rust_unit_includes_let_nested_function_and_overlapping_annotation() {
    let out = code_own_key_rust(CODE_OWN_KEY_RUST).await;
    let outer = code_own_key_node(&out.nodes, "code.function_item", "outer");
    let expected = OwnContentFingerprint::from_unit_bytes(
        b"fn outer() {\n    let file = File::open(\"x\").ok();\n    fn inner() { drop(0); }\n    drop(file);\n}"
    );
    assert_eq!(
        outer.core.own_content_fingerprint.as_ref(),
        Some(&expected),
        "a declared Unit owns its full source, even with contains and annotates overlaps"
    );

    let edited = code_own_key_rust(
        "fn outer() {\n    let file = File::open(\"longer\").ok();\n    fn inner() { drop(0); }\n    drop(file);\n}"
    ).await;
    let changed = code_own_key_node(&edited.nodes, "code.function_item", "outer");
    let changed_expected = OwnContentFingerprint::from_unit_bytes(
        b"fn outer() {\n    let file = File::open(\"longer\").ok();\n    fn inner() { drop(0); }\n    drop(file);\n}"
    );
    assert_eq!(
        changed.core.own_content_fingerprint.as_ref(),
        Some(&changed_expected)
    );
    assert_ne!(
        expected, changed_expected,
        "statement edits change the owning unit key"
    );
}

#[tokio::test]
async fn code_own_key_rust_content_stripping_preserves_known_full_unit_key() {
    let mut out = code_own_key_rust(CODE_OWN_KEY_RUST).await;
    let expected = OwnContentFingerprint::from_unit_bytes(
        b"fn outer() {\n    let file = File::open(\"x\").ok();\n    fn inner() { drop(0); }\n    drop(file);\n}"
    );
    let before = code_own_key_node(&out.nodes, "code.function_item", "outer");
    assert!(
        before.core.content.is_some(),
        "strip control begins with source content"
    );
    assert_eq!(
        before.core.own_content_fingerprint.as_ref(),
        Some(&expected),
        "strip invariance requires a known key, not None == None"
    );
    hylla_ingest::builder::code::strip_container_content(&mut out.nodes, &out.edges);
    let after = code_own_key_node(&out.nodes, "code.function_item", "outer");
    assert_eq!(
        after.core.content, None,
        "the public production strip pass ran"
    );
    assert_eq!(after.core.own_content_fingerprint.as_ref(), Some(&expected));
}
