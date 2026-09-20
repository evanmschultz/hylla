//! Ids are relative to the artifact root; code nodes are language units and
//! the containers above them, never files (DL-348 items 2 and 4).

mod support;

use std::collections::BTreeSet;

use support::*;

#[tokio::test(flavor = "multi_thread")]
async fn ids_identical_across_two_checkout_directories() {
    let first = Foundation::new();
    let second = Foundation::new();
    first.ingest_ok().await;
    second.ingest_ok().await;
    let ids = |nodes: Vec<hylla_model::Node>| -> BTreeSet<String> {
        nodes.into_iter().map(|n| n.core.id.to_string()).collect()
    };
    let a = ids(first.nodes().await);
    let b = ids(second.nodes().await);
    let only_first: Vec<_> = a.difference(&b).take(3).collect();
    assert!(
        a == b,
        "the same commit ingested from two checkout directories yields different ids \
         ({} differ), e.g. {only_first:?}",
        a.symmetric_difference(&b).count()
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn no_id_or_path_contains_checkout_root() {
    let world = Foundation::new();
    world.ingest_ok().await;
    let root = world.repo_root().as_str().to_owned();
    let canonical = std::fs::canonicalize(world.repo_root())
        .expect("setup: canonicalize checkout")
        .to_string_lossy()
        .into_owned();
    let leaks: Vec<String> = world
        .nodes()
        .await
        .into_iter()
        .flat_map(|n| {
            let mut texts = vec![n.core.id.to_string(), n.core.name.to_string()];
            if let Some(l) = &n.core.locator {
                texts.push(l.file_path.to_string());
            }
            texts
        })
        .filter(|t| t.contains(&root) || t.contains(&canonical))
        .collect();
    assert!(
        leaks.is_empty(),
        "{} node ids/names/paths carry the checkout root `{root}`, e.g. {:?}",
        leaks.len(),
        leaks.first()
    );
}

/// The Go package `geometry` spans two files; one container node stands above
/// both, and it is the package rather than the artifact at the top of every
/// chain.
#[tokio::test(flavor = "multi_thread")]
async fn container_tier_node_contains_units() {
    let world = Foundation::new();
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let edges = world.edges().await;
    let area = &unit(&nodes, "go/geometry/area.go", "SquareArea").core.id;
    let perimeter = &unit(&nodes, "go/geometry/perimeter.go", "SquarePerimeter")
        .core
        .id;
    let container = common_container(&edges, &[area, perimeter]);
    let kind = container
        .as_ref()
        .and_then(|c| nodes.iter().find(|n| &n.core.id == c))
        .map(|n| n.core.kind.as_str().to_owned());
    assert!(
        kind.as_deref()
            .is_some_and(|k| k.starts_with("container.") && k != "container.artifact"),
        "the nearest node above both SquareArea (area.go) and SquarePerimeter (perimeter.go) \
         is {container:?} of kind {kind:?}: the Go package `geometry` is not a node above its \
         files"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn no_code_file_nodes() {
    let world = Foundation::new();
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    assert!(!nodes.is_empty(), "precondition: ingest wrote nodes");
    let files: Vec<String> = nodes
        .iter()
        .filter(|n| n.core.kind == "code.File")
        .map(|n| n.core.id.to_string())
        .collect();
    assert!(
        files.is_empty(),
        "{} `code.File` nodes exist; code nodes are language units, never files: {:?}",
        files.len(),
        files.first()
    );
}
