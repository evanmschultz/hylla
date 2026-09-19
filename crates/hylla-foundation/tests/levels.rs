//! LEVEL means dependency level: 0 relies on no code defined inside the
//! artifact; the top level is always the artifact itself (DL-348 item 2).
//! Levels are read where production exposes them: the ready frontier, drained
//! to exhaustion through the real submit handler.
//!
//! Contract later units must meet, because these tests read it:
//! - a node's level is the `level` of the ready-frontier dispatch that offered it;
//! - the artifact node's id is `NodeIdBuilder::new(<artifact>).build()`, i.e.
//!   `<artifact_id>@<branch>` with no path segment, and it is offered too;
//! - a container is the node holding `contains` edges to units of both
//!   `go/geometry/*.go` files.

mod support;

use std::collections::{BTreeMap, BTreeSet};

use support::*;

async fn drained() -> (
    Vec<hylla_model::Node>,
    Vec<hylla_model::Edge>,
    BTreeMap<hylla_model::NodeId, u32>,
) {
    let world = Foundation::new();
    world.ingest_ok().await;
    let levels = world.drain(|n| format!("summary of {}", n.core.name)).await;
    (world.nodes().await, world.edges().await, levels)
}

/// Go: SquareArea, SquarePerimeter and Title use only the standard library;
/// Describe and Report call fixture code.
#[tokio::test(flavor = "multi_thread")]
async fn level_zero_is_function_with_no_internal_deps() {
    let (nodes, _, levels) = drained().await;
    let functions = [
        ("go/geometry/area.go", "SquareArea"),
        ("go/geometry/perimeter.go", "SquarePerimeter"),
        ("go/report/report.go", "Title"),
        ("go/geometry/area.go", "Describe"),
        ("go/report/report.go", "Report"),
    ];
    let level_zero: BTreeSet<&str> = functions
        .iter()
        .filter(|(file, name)| levels.get(&unit(&nodes, file, name).core.id) == Some(&0))
        .map(|(_, name)| *name)
        .collect();
    let expected: BTreeSet<&str> = ["SquareArea", "SquarePerimeter", "Title"].into();
    let observed: Vec<_> = functions
        .iter()
        .map(|(file, name)| (*name, levels.get(&unit(&nodes, file, name).core.id)))
        .collect();
    assert!(
        level_zero == expected,
        "level 0 must be exactly the Go functions with no internal deps {expected:?}; \
         observed levels {observed:?}"
    );
}

/// Python `report` calls `square_area` in another module.
#[tokio::test(flavor = "multi_thread")]
async fn caller_level_exceeds_callee_level() {
    let (nodes, _, levels) = drained().await;
    let caller = levels.get(&unit(&nodes, "python/pkg/report.py", "report").core.id);
    let callee = levels.get(
        &unit(&nodes, "python/pkg/geometry.py", "square_area")
            .core
            .id,
    );
    assert!(
        matches!((caller, callee), (Some(r), Some(e)) if r > e),
        "caller `report` level {caller:?} must exceed callee `square_area` level {callee:?}"
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn artifact_node_is_highest_level() {
    let (_, _, levels) = drained().await;
    let artifact = artifact_node_id();
    let artifact_level = levels.get(&artifact);
    let highest_other = levels
        .iter()
        .filter(|(id, _)| **id != artifact)
        .map(|(_, l)| *l)
        .max();
    assert!(
        matches!((artifact_level, highest_other), (Some(a), Some(o)) if *a > o),
        "artifact node `{artifact}` level {artifact_level:?} must exceed every other level \
         (highest other {highest_other:?})"
    );
}

/// Encodes the planner's Q1 recommendation (container level = 1 + the highest
/// level it contains), which the developer has not yet ruled.
#[tokio::test(flavor = "multi_thread")]
async fn container_level_follows_ruled_rule() {
    let (nodes, edges, levels) = drained().await;
    let area = &unit(&nodes, "go/geometry/area.go", "SquareArea").core.id;
    let perimeter = &unit(&nodes, "go/geometry/perimeter.go", "SquarePerimeter")
        .core
        .id;
    let container = common_container(&edges, &[area, perimeter]);
    let verdict = container.as_ref().map(|c| {
        let inner = contains_children(&edges, c)
            .iter()
            .filter_map(|child| levels.get(child))
            .max()
            .copied();
        (levels.get(c).copied(), inner)
    });
    assert!(
        matches!(verdict, Some((Some(c), Some(inner))) if c == inner + 1),
        "Go package `geometry` container: (level, highest contained level) = {verdict:?}; \
         expected level = 1 + highest contained (Q1 recommendation, pending ruling). None = no \
         container node above the files"
    );
}
