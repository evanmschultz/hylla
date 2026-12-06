//! Fast integration tier ("fast" =in-process SQLite, real bage parse,
//! and real-data fixtures, no Docker): [`hylla_ingest::builder::code`]
//! applied to a REAL [`SqliteStorage`].
//!
//! Acceptance: a declaration's id is its path, so a renamed declaration's
//! re-ingest closes the old id and opens the new one, mints no alias edge,
//! and leaves the summary of the old row in its history.

use camino::Utf8PathBuf;
use futures::StreamExt;
use hylla_ingest::builder::CodeBuilder;
use hylla_ingest::parser::FileParser;
use hylla_model::{
    ArtifactRef, ChangeSet, Enrichment, EnrichmentStatus, Node, NodeId, NodeQuery, Scope, Snapshot,
    SnapshotPredicate,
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

/// A renamed declaration is a new node at its new path: the re-ingest closes
/// the old id, opens the new one, mints no alias edge, and the summary the old
/// row held stays readable in its history.
#[tokio::test]
async fn builder_code_rename_reingest_closes_the_old_id_opens_the_new_one_and_keeps_history() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
    let scope = Scope::Artifact(artifact.clone());
    let dir = TempDir::new().unwrap();

    // Snapshot 1: `fn foo`.
    let path = write_fixture(&dir, "fn foo() -> i32 {\n    1\n}\n");
    let parsed_v1 = FileParser::new().parse_file(&path).unwrap();
    let out_v1 = CodeBuilder::new()
        .build_file(&artifact, Snapshot::new(1), &parsed_v1)
        .expect("build v1");
    let foo_id = foo_decl_id(&out_v1.nodes);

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
    // pipeline), re-applied at the SAME snapshot_start so it updates the
    // still-open v1 row in place rather than opening a new window.
    let mut enriched = storage.get_node(&scope, &foo_id).await.unwrap();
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

    // Snapshot 2: the same top-level function, renamed `foo` -> `bar`.
    let path_v2 = write_fixture(&dir, "fn bar() -> i32 {\n    1\n}\n");
    let parsed_v2 = FileParser::new().parse_file(&path_v2).unwrap();
    let out_v2 = CodeBuilder::new()
        .build_file(&artifact, Snapshot::new(2), &parsed_v2)
        .expect("build v2");

    let bar_id = foo_decl_id_named(&out_v2.nodes, "bar");
    assert_ne!(bar_id, foo_id, "the renamed function is a new node");
    assert_eq!(
        bar_id.as_str(),
        format!("{}/bar", foo_id.as_str().trim_end_matches("/foo")),
        "its id is its new path"
    );
    assert!(
        out_v2.edges.iter().all(|e| e.label() != "renamed-to"),
        "no alias edge joins the two: {:?}",
        out_v2.edges
    );

    storage
        .apply(ChangeSet {
            scope: scope.clone(),
            evict_file_paths: vec![parsed_v2.file_path.clone()],
            nodes: out_v2.nodes,
            edges: out_v2.edges,
        })
        .await
        .expect("apply v2");

    let at = |v: i64| SnapshotPredicate::at(Snapshot::new(v));
    let ids_at = |snapshot: Option<SnapshotPredicate>| {
        let scope = scope.clone();
        let storage = &storage;
        async move {
            storage
                .nodes(NodeQuery {
                    scope: Some(scope),
                    snapshot,
                    ..Default::default()
                })
                .map(|r| r.expect("stream item"))
                .collect::<Vec<Node>>()
                .await
        }
    };
    let head = ids_at(None).await;
    assert!(
        head.iter().any(|n| n.core.id == bar_id),
        "the new id is open at head"
    );
    assert!(
        head.iter().all(|n| n.core.id != foo_id),
        "the old id is closed at head"
    );
    let historical = ids_at(Some(at(1))).await;
    let old = historical
        .iter()
        .find(|n| n.core.id == foo_id)
        .expect("the old id is in the v1 history");
    assert_eq!(old.core.name.as_str(), "foo");
    assert!(
        old.enrichment.is_some(),
        "the summary attached to the old id stays readable at as_of(1)"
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

    let out_v1 = CodeBuilder::new()
        .build_file(&artifact, Snapshot::new(1), &parsed)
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
    let out_v2 = CodeBuilder::new()
        .build_file(&artifact, Snapshot::new(2), &parsed)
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
    let artifact = ArtifactRef::new("github.com/me/edges", "main").unwrap();
    let dir = TempDir::new().unwrap();

    let path = write_fixture(
        &dir,
        "use std::collections::HashMap;\n\nimpl Foo {\n    fn method(&self) {}\n}\n",
    );
    let parsed = FileParser::new().parse_file(&path).unwrap();
    let out = CodeBuilder::new()
        .build_file(&artifact, Snapshot::new(1), &parsed)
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
        "build_file must mint NO imports edge (import linkage belongs to the \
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
    let out_v1 = CodeBuilder::new()
        .build_file(&artifact, Snapshot::new(1), &parsed_v1)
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
    let out_v2 = CodeBuilder::new()
        .build_file(&artifact, Snapshot::new(2), &parsed_v2)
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

/// A rename in the same re-ingest that inserts a new sibling before it: each
/// function is the node at its own current path. Neither takes the old id,
/// and no alias edge is minted. v1 = `fn widgetHandler(){1}`; v2 =
/// `fn totallyNewThing(){9}\nfn widgetHandlerV2(){1}`.
#[tokio::test]
async fn builder_code_rename_plus_new_sibling_inserted_before_it_does_not_misattribute_identity() {
    let artifact = ArtifactRef::new("github.com/me/rename-plus-new-sibling", "main").unwrap();
    let dir = TempDir::new().unwrap();
    let cases = [
        (
            "a new sibling with an unrelated name",
            "fn widgetHandler() -> i32 {\n    1\n}\n",
            "fn totallyNewThing() -> i32 {\n    9\n}\nfn widgetHandlerV2() -> i32 {\n    1\n}\n",
            "widgetHandler",
            ["totallyNewThing", "widgetHandlerV2"],
        ),
        (
            "a new sibling as close to the old name as the renamed one",
            "fn abc() -> i32 {\n    1\n}\n",
            "fn abe() -> i32 {\n    2\n}\nfn abd() -> i32 {\n    1\n}\n",
            "abc",
            ["abe", "abd"],
        ),
    ];
    for (case, v1, v2, old, new) in cases {
        let path = write_fixture(&dir, v1);
        let parsed_v1 = FileParser::new().parse_file(&path).unwrap();
        let out_v1 = CodeBuilder::new()
            .build_file(&artifact, Snapshot::new(1), &parsed_v1)
            .expect("build v1");
        let old_id = foo_decl_id_named(&out_v1.nodes, old);

        let path_v2 = write_fixture(&dir, v2);
        let parsed_v2 = FileParser::new().parse_file(&path_v2).unwrap();
        let out_v2 = CodeBuilder::new()
            .build_file(&artifact, Snapshot::new(2), &parsed_v2)
            .expect("build v2");
        for name in new {
            let id = foo_decl_id_named(&out_v2.nodes, name);
            assert_ne!(id, old_id, "{case}: {name} must not take {old}'s id");
            assert!(
                id.as_str().ends_with(&format!("/{name}")),
                "{case}: {name}'s id is its path: {id}"
            );
        }
        assert!(
            out_v2.edges.iter().all(|e| e.label() != "renamed-to"),
            "{case}: no alias edge"
        );
    }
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

    let out = CodeBuilder::new()
        .build_file(&artifact, Snapshot::new(1), &parsed)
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

/// Content is stored ONCE at the builder seam: a node with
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
    let mut out = CodeBuilder::new()
        .build_file(&artifact, Snapshot::new(1), &parsed)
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

/// Tier-2 acceptance (1,2,3): ingesting a Rust fn with `File::open` + `drop`
/// mints `code.ResourceAcquisition` + `code.ResourceRelease` tier-2 nodes,
/// each with an EXTRACTED `annotates` edge to its enclosing FUNCTION node,
/// each holding NO bytes of its own — its locator range lies inside the
/// function's, which is where those bytes are stored — and NO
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
    let out = CodeBuilder::new()
        .build_file(&artifact, Snapshot::new(1), &parsed)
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

/// Tier-2 acceptance (7, in-crate seam proxy): every emitted `code.<Family>`
/// tier-2 node's subtype is EXACTLY one of the frozen substrate taxonomy. The
/// end-to-end eligibility assert lives in `hylla-enrich`.
#[tokio::test]
async fn builder_code_tier2_node_kinds_match_the_enrichment_substrate_taxonomy() {
    let artifact = ArtifactRef::new("github.com/me/tier2-kinds", "main").unwrap();
    let dir = TempDir::new().unwrap();

    let src = "use std::fs::File;\nfn work() {\n    File::open(\"x\").ok();\n    drop(0);\n    return;\n}\n";
    let path = write_fixture(&dir, src);
    let parsed = FileParser::new().parse_file(&path).unwrap();
    let out = CodeBuilder::new()
        .build_file(&artifact, Snapshot::new(1), &parsed)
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

/// Tier-2 acceptance (6): two byte-identical sibling `drop()` calls in one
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
    let out = CodeBuilder::new()
        .build_file(&artifact, Snapshot::new(1), &parsed)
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

/// Tier-2 acceptance (4): a forward-only re-ingest of the same source closes the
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

    let out_v1 = CodeBuilder::new()
        .build_file(&artifact, Snapshot::new(1), &parsed)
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

    let out_v2 = CodeBuilder::new()
        .build_file(&artifact, Snapshot::new(2), &parsed)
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
    let out = CodeBuilder::new()
        .build_file(artifact, Snapshot::new(version), &parsed)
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

/// Siblings of one name take their suffixes by their current order alone,
/// whatever a prior ingest held: each step builds after the one before, and
/// every id is the path its current name and place mint.
#[tokio::test]
async fn builder_code_sibling_suffixes_follow_the_current_names_alone() {
    let storage = store().await;
    let artifact = ArtifactRef::new("github.com/me/held-slug", "main").unwrap();
    let dir = TempDir::new().unwrap();
    // Each declaration's kind, name and the last segment of its id.
    type Expected<'a> = &'a [(&'a str, &'a str, &'a str)];
    let steps: [(&str, Expected); 4] = [
        (
            "struct foo;\n\nfn foo() -> i32 {\n    1\n}\n",
            &[
                ("code.struct_item", "foo", "foo"),
                ("code.function_item", "foo", "foo-2"),
            ],
        ),
        (
            "fn foo() -> i32 {\n    1\n}\n\nenum foo {\n    A,\n}\n",
            &[
                ("code.function_item", "foo", "foo"),
                ("code.enum_item", "foo", "foo-2"),
            ],
        ),
        (
            "fn bar() -> i32 {\n    1\n}\n",
            &[("code.function_item", "bar", "bar")],
        ),
        (
            "struct foo;\n\nfn bar() -> i32 {\n    2\n}\n",
            &[
                ("code.struct_item", "foo", "foo"),
                ("code.function_item", "bar", "bar"),
            ],
        ),
    ];
    for (n, (src, expected)) in steps.into_iter().enumerate() {
        let path = write_fixture(&dir, src);
        let decls = build_and_apply(&storage, &artifact, n as i64 + 1, &path).await;
        assert_distinct_ids(&decls);
        for (kind, name, segment) in expected {
            let id = id_of(&decls, kind, name);
            assert!(
                id.as_str().ends_with(&format!("lib.rs/{segment}")),
                "step {}: {kind} {name} is {id}, not .../{segment}",
                n + 1
            );
        }
    }
}

/// A name holding `/` or `%` never splits its id: below its parent, every decl
/// id is exactly ONE segment, and that segment unescapes to the node's name
/// (plus any dedup suffix). Real names TypeScript allows.
#[tokio::test]
async fn builder_code_a_slash_inside_a_name_stays_inside_one_id_segment() {
    let artifact = ArtifactRef::new("github.com/me/slash-names", "main").unwrap();
    let dir = TempDir::new().unwrap();
    let ts = write_named(
        &dir,
        "shapes.ts",
        "export class Box {\n  ['a/b'](): number {\n    return 1;\n  }\n  '/'(): number {\n    return 2;\n  }\n  \
         '//'(): number {\n    return 3;\n  }\n  'x%2Fy'(): number {\n    return 4;\n  }\n  \
         'a/b/c'(): number {\n    return 5;\n  }\n  '/='(): number {\n    return 6;\n  }\n}\n\n\
         declare module \"pkg/sub\" {\n  export function helper(): void;\n}\n",
    );

    let mut named_with_slash = 0;
    let parsed = FileParser::new().parse_file(&ts).unwrap();
    let out = CodeBuilder::new()
        .build_file(&artifact, Snapshot::new(1), &parsed)
        .unwrap_or_else(|e| panic!("{ts}: {e}"));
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

/// Tier-2 acceptance (5): a file with NO tier-2 sites (only a plain decl) mints
/// ZERO tier-2 nodes — ingest is byte-identical to before this unit.
#[tokio::test]
async fn builder_code_file_with_no_tier2_sites_mints_no_substrate_nodes() {
    let artifact = ArtifactRef::new("github.com/me/no-tier2", "main").unwrap();
    let dir = TempDir::new().unwrap();

    let path = write_fixture(&dir, "fn foo() -> i32 {\n    1\n}\n");
    let parsed = FileParser::new().parse_file(&path).unwrap();
    let out = CodeBuilder::new()
        .build_file(&artifact, Snapshot::new(1), &parsed)
        .expect("build");

    assert!(
        out.nodes.iter().all(|n| !is_tier2(n)),
        "a file with no resource/control-flow sites mints no tier-2 nodes"
    );
}

/// A function expression bound to a name (`const f = () => …`) is named by
/// its binding, which stands before its own bytes: its name start is that
/// binding's, where a language server places the function.
#[tokio::test]
async fn builder_code_a_function_bound_to_a_name_starts_at_that_name() {
    let artifact = ArtifactRef::new("github.com/me/foo", "main").unwrap();
    let dir = TempDir::new().unwrap();
    let src = "export function main() {\n  const panel = (id: string) => id;\n  return panel(\"x\");\n}\n";
    let path = Utf8PathBuf::from_path_buf(dir.path().join("main.ts")).expect("utf8 path");
    std::fs::write(&path, src).expect("write fixture");
    let parsed = FileParser::new().parse_file(&path).unwrap();
    let out = CodeBuilder::new()
        .build_file(&artifact, Snapshot::new(1), &parsed)
        .expect("build");
    let arrow = out
        .nodes
        .iter()
        .find(|n| n.core.kind.as_str() == "code.arrow_function")
        .expect("the arrow function is a node");
    let locator = arrow.core.locator.as_ref().expect("located");
    assert_eq!(
        &src[locator.start_byte as usize..locator.end_byte as usize],
        "(id: string) => id"
    );
    let at = out
        .name_starts
        .iter()
        .find(|(id, _)| *id == arrow.core.id)
        .map(|(_, at)| *at);
    assert_eq!(at, src.find("panel").map(|at| at as u64));
}
