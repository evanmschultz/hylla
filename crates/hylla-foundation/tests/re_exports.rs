//! A re-export and an `implements` are dependencies: the re-exporting node and
//! the implementing type wait for, and are grounded in, what they expose or
//! implement; a change to it re-summarises them; cycles drain (DL-398).

mod support;

use std::collections::{BTreeMap, BTreeSet};

use hylla_enrich::handlers::context::enrichment_context;
use hylla_enrich::handlers::ready::enrichment_ready_snapshot;
use hylla_enrich::{Eligibility, EligibilityPolicy as _};
use hylla_model::{EdgeFamily, Node, NodeId, SnapshotPredicate};
use support::*;

const RUST_CARGO: &str = "[package]\nname = \"reexports_rust\"\nversion = \"0.1.0\"\n\
                          edition = \"2021\"\npublish = false\n\n[workspace]\n\n[dependencies]\n";
const RUST_LIB: &str = "mod shapes;\nmod square;\nmod util;\n\npub use square::Square;\n\
                        pub use util::*;\n\npub fn root() -> u32 {\n    util::double(1)\n}\n";
const RUST_SHAPES: &str = "pub trait Shape {\n    fn area(&self) -> f64;\n}\n";
const RUST_SQUARE: &str = "use crate::shapes::Shape;\n\npub struct Square {\n    pub side: f64,\n}\n\n\
                           impl Shape for Square {\n    fn area(&self) -> f64 {\n        \
                           self.side * self.side\n    }\n}\n";
const RUST_UTIL: &str = "pub fn double(x: u32) -> u32 {\n    x * 2\n}\n";

fn rust_files() -> Files {
    Files::from([
        ("Cargo.toml".to_owned(), RUST_CARGO.into()),
        ("src/lib.rs".to_owned(), RUST_LIB.into()),
        ("src/shapes.rs".to_owned(), RUST_SHAPES.into()),
        ("src/square.rs".to_owned(), RUST_SQUARE.into()),
        ("src/util.rs".to_owned(), RUST_UTIL.into()),
    ])
}

const PY_INIT: &str = "from .shapes import Square\nfrom . import util\n";
const PY_SHAPES: &str = concat!(
    "class Square:\n",
    "    def __init__(self, side):\n",
    "        self.side = side\n",
    "\n",
    "    def area(self):\n",
    "        return self.side * self.side\n",
);
const PY_UTIL: &str = "def double(x):\n    return x * 2\n";

fn python_files() -> Files {
    Files::from([
        ("pkg/__init__.py".to_owned(), PY_INIT.into()),
        ("pkg/shapes.py".to_owned(), PY_SHAPES.into()),
        ("pkg/util.py".to_owned(), PY_UTIL.into()),
    ])
}

const TS_CONFIG: &str = "{\n  \"compilerOptions\": {\n    \"target\": \"ES2022\",\n    \
                         \"module\": \"ES2022\",\n    \"moduleResolution\": \"bundler\",\n    \
                         \"strict\": true,\n    \"noEmit\": true\n  },\n  \"include\": [\"*.ts\"]\n}\n";
const TS_INDEX: &str = "export { Square } from \"./shapes\";\nexport * from \"./util\";\n";
const TS_SHAPES: &str = "export class Square {\n  constructor(private side: number) {}\n\n  \
                         area(): number {\n    return this.side * this.side;\n  }\n}\n";
const TS_UTIL: &str = "export function double(x: number): number {\n  return x * 2;\n}\n";

fn typescript_files() -> Files {
    Files::from([
        ("tsconfig.json".to_owned(), TS_CONFIG.into()),
        ("index.ts".to_owned(), TS_INDEX.into()),
        ("shapes.ts".to_owned(), TS_SHAPES.into()),
        ("util.ts".to_owned(), TS_UTIL.into()),
    ])
}

fn file_node(nodes: &[Node], path: &str) -> NodeId {
    nodes
        .iter()
        .find(|n| {
            n.core.kind.as_str() == hylla_model::node::SOURCE_FILE_KIND && n.core.name == path
        })
        .unwrap_or_else(|| panic!("precondition: file node `{path}`"))
        .core
        .id
        .clone()
}

/// Every open `re-exports` edge, as (from, to, provenance).
fn re_exports(edges: &[hylla_model::Edge]) -> BTreeSet<(NodeId, NodeId, String)> {
    edges
        .iter()
        .filter(|e| {
            e.edge_family == EdgeFamily::DependsOn
                && e.relation_kind.as_deref() == Some("re-exports")
        })
        .map(|e| (e.from.clone(), e.to.clone(), e.algo_provenance.to_string()))
        .collect()
}

/// The exact re-export edges `world` holds are `from` -> each of `to`, by the
/// server's definition answer; the module a path passes through is not one.
async fn assert_exposes(world: &Foundation, from: &str, to: &[(&str, Option<&str>)]) {
    let nodes = world.nodes().await;
    let edges = world.edges().await;
    let expected: BTreeSet<(NodeId, NodeId, String)> = to
        .iter()
        .map(|(file, name)| {
            let target = match name {
                Some(name) => unit(&nodes, file, name).core.id.clone(),
                None => file_node(&nodes, file),
            };
            (
                file_node(&nodes, from),
                target,
                "lsp.definition@0.1.0".to_owned(),
            )
        })
        .collect();
    assert_eq!(
        re_exports(&edges),
        expected,
        "`{from}` must depend on exactly what it re-exports. Edges present: {:?}",
        relations_summary(&edges)
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn rust_pub_use_depends_on_what_it_exposes() {
    require_server("rust");
    let world = Foundation::with_files(rust_files());
    let report = world.ingest_ok().await;
    assert_exposes(
        &world,
        "src/lib.rs",
        &[("src/square.rs", Some("Square")), ("src/util.rs", None)],
    )
    .await;
    assert!(
        report.ingest.re_export_gaps.is_empty(),
        "{:?}",
        report.ingest.re_export_gaps
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn python_from_import_depends_on_what_it_binds() {
    require_server("python");
    let world = Foundation::with_files(python_files());
    let report = world.ingest_ok().await;
    assert_exposes(
        &world,
        "pkg/__init__.py",
        &[("pkg/shapes.py", Some("Square")), ("pkg/util.py", None)],
    )
    .await;
    assert!(
        report.ingest.re_export_gaps.is_empty(),
        "{:?}",
        report.ingest.re_export_gaps
    );
}

#[tokio::test(flavor = "multi_thread")]
async fn typescript_export_from_depends_on_what_it_forwards() {
    require_server("typescript");
    let world = Foundation::with_files(typescript_files());
    let report = world.ingest_ok().await;
    assert_exposes(
        &world,
        "index.ts",
        &[("shapes.ts", Some("Square")), ("util.ts", None)],
    )
    .await;
    assert!(
        report.ingest.re_export_gaps.is_empty(),
        "{:?}",
        report.ingest.re_export_gaps
    );
}

/// Every `re-exports` edge as (from, to), for comparison without provenance.
fn re_export_pairs(edges: &[hylla_model::Edge]) -> BTreeSet<(NodeId, NodeId)> {
    re_exports(edges)
        .into_iter()
        .map(|(from, to, _)| (from, to))
        .collect()
}

/// A sibling re-exporting through its parent's path depends on the name it
/// exposes and never on the parent module file: the dogfood shape
/// `pub use crate::lsp::symbols::first_import_uses;`, and a child-to-sibling
/// `pub use crate::a::c::Y;`. The parent module is then its own unit,
/// summarised after the child it declares.
#[tokio::test(flavor = "multi_thread")]
async fn rust_a_path_through_the_parent_module_does_not_link_to_it() {
    require_server("rust");
    let world = Foundation::with_files(Files::from([
        ("Cargo.toml".to_owned(), RUST_CARGO.into()),
        ("src/lib.rs".to_owned(), "pub mod a;\npub mod lsp;\n".into()),
        (
            "src/lsp/mod.rs".to_owned(),
            "pub mod calls;\npub mod symbols;\n".into(),
        ),
        (
            "src/lsp/calls.rs".to_owned(),
            "pub use crate::lsp::symbols::first_import_uses;\n".into(),
        ),
        (
            "src/lsp/symbols.rs".to_owned(),
            "pub fn first_import_uses() -> usize {\n    0\n}\n".into(),
        ),
        ("src/a/mod.rs".to_owned(), "pub mod b;\npub mod c;\n".into()),
        ("src/a/b.rs".to_owned(), "pub use crate::a::c::Y;\n".into()),
        ("src/a/c.rs".to_owned(), "pub struct Y;\n".into()),
    ]));
    let report = world.ingest_ok().await;
    assert!(
        report.ingest.re_export_gaps.is_empty(),
        "{:?}",
        report.ingest.re_export_gaps
    );
    let nodes = world.nodes().await;
    let calls = file_node(&nodes, "src/lsp/calls.rs");
    let first = unit(&nodes, "src/lsp/symbols.rs", "first_import_uses")
        .core
        .id
        .clone();
    let b = file_node(&nodes, "src/a/b.rs");
    let y = unit(&nodes, "src/a/c.rs", "Y").core.id.clone();
    assert_eq!(
        re_export_pairs(&world.edges().await),
        BTreeSet::from([(calls.clone(), first.clone()), (b.clone(), y.clone())]),
        "a re-export links only to the name it exposes"
    );

    let order = world.drain(|n| format!("summary of {}", n.core.id)).await;
    for (parent, child, exposed) in [
        (file_node(&nodes, "src/lsp/mod.rs"), &calls, &first),
        (file_node(&nodes, "src/a/mod.rs"), &b, &y),
    ] {
        assert!(
            order[child] > order[exposed],
            "`{child}` summarised before what it re-exports"
        );
        assert!(
            order[&parent] > order[child],
            "`{parent}` shares a unit with, or precedes, its child `{child}`: {} vs {}",
            order[&parent],
            order[child]
        );
    }
    assert!(never_offered(&world, &order).await.is_empty());
}

/// A sub-package facade importing through its parent package
/// (`from pkg.other import helper`) depends on `helper`, never on
/// `pkg/__init__.py`, so a parent re-exporting the sub-package stays a
/// separate unit summarised after it. A plain module's from-import is no
/// re-export: the name it uses is already an `imports` edge.
#[tokio::test(flavor = "multi_thread")]
async fn python_a_path_through_the_parent_package_does_not_link_to_it() {
    require_server("python");
    let world = Foundation::with_files(Files::from([
        ("pkg/__init__.py".to_owned(), "from . import sub\n".into()),
        (
            "pkg/sub/__init__.py".to_owned(),
            "from pkg.other import helper\n".into(),
        ),
        (
            "pkg/other.py".to_owned(),
            "def helper():\n    return 1\n".into(),
        ),
        (
            "pkg/deep.py".to_owned(),
            "from pkg.other import helper\n\n\ndef run():\n    return helper()\n".into(),
        ),
    ]));
    let report = world.ingest_ok().await;
    assert!(
        report.ingest.re_export_gaps.is_empty(),
        "{:?}",
        report.ingest.re_export_gaps
    );
    let nodes = world.nodes().await;
    let init = file_node(&nodes, "pkg/__init__.py");
    let sub = file_node(&nodes, "pkg/sub/__init__.py");
    let helper = unit(&nodes, "pkg/other.py", "helper").core.id.clone();
    let edges = world.edges().await;
    assert_eq!(
        re_export_pairs(&edges),
        BTreeSet::from([(init.clone(), sub.clone()), (sub.clone(), helper.clone())]),
        "a re-export links only to the name it exposes"
    );
    let run = unit(&nodes, "pkg/deep.py", "run").core.id.clone();
    assert!(
        has_relation(&edges, &run, &helper, "imports"),
        "precondition for leaving plain modules to the imports pass: {:?}",
        relations_summary(&edges)
    );

    let order = world.drain(|n| format!("summary of {}", n.core.id)).await;
    assert!(order[&sub] > order[&helper]);
    assert!(
        order[&init] > order[&sub],
        "`pkg/__init__.py` shares a unit with, or precedes, `pkg/sub/__init__.py`: {} vs {}",
        order[&init],
        order[&sub]
    );
    assert!(never_offered(&world, &order).await.is_empty());
}

/// `export default "hello"` holds a string but forwards nothing: no gap.
#[tokio::test(flavor = "multi_thread")]
async fn typescript_a_default_string_export_is_no_re_export() {
    require_server("typescript");
    let mut files = typescript_files();
    files.insert(
        "greeting.ts".to_owned(),
        "export default \"hello\";\n".into(),
    );
    let world = Foundation::with_files(files);
    let report = world.ingest_ok().await;
    assert!(
        report.ingest.re_export_gaps.is_empty(),
        "{:?}",
        report.ingest.re_export_gaps
    );
    let greeting = file_node(&world.nodes().await, "greeting.ts");
    assert!(
        !re_export_pairs(&world.edges().await)
            .iter()
            .any(|(from, _)| from == &greeting)
    );
}

/// The ids first offered by the ready frontier.
async fn offered_first(world: &Foundation) -> BTreeSet<NodeId> {
    let store = Foundation::store(world.storage().await);
    let policy = world.eligibility().await;
    let at = SnapshotPredicate::at(world.head().await);
    enrichment_ready_snapshot(&store, &policy, &scope(), at)
        .await
        .expect("ready frontier")
        .candidates
        .into_iter()
        .flat_map(|c| c.dispatch.node_ids)
        .collect()
}

/// The dependency summaries `id`'s context hands an agent.
async fn grounding(world: &Foundation, id: &NodeId) -> BTreeMap<NodeId, Option<String>> {
    let store = Foundation::store(world.storage().await);
    let context = enrichment_context(
        &store,
        &world.eligibility().await,
        &scope(),
        id,
        SnapshotPredicate::at(world.head().await),
    )
    .await
    .expect("context");
    context
        .dependencies
        .into_iter()
        .map(|d| (d.id, d.enrichment.map(|e| e.summary)))
        .collect()
}

/// Every eligible node the drain never offered: a deadlocked frontier leaves
/// some behind.
async fn never_offered(world: &Foundation, order: &BTreeMap<NodeId, u32>) -> Vec<NodeId> {
    let policy = world.eligibility().await;
    world
        .nodes()
        .await
        .into_iter()
        .filter(|n| {
            matches!(
                policy.classify(&n.core).expect("classify"),
                Eligibility::Summarizable
            )
        })
        .map(|n| n.core.id)
        .filter(|id| !order.contains_key(id))
        .collect()
}

/// `index.ts` waits for `Square` and `util.ts`, and its context hands their
/// summaries over.
#[tokio::test(flavor = "multi_thread")]
async fn a_barrel_waits_for_and_is_grounded_in_what_it_exposes() {
    require_server("typescript");
    let world = Foundation::with_files(typescript_files());
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let index = file_node(&nodes, "index.ts");
    let square = unit(&nodes, "shapes.ts", "Square").core.id.clone();
    let util = file_node(&nodes, "util.ts");
    assert!(
        !offered_first(&world).await.contains(&index),
        "`index.ts` was offered before what it re-exports carried a summary"
    );
    let order = world.drain(|n| format!("summary of {}", n.core.id)).await;
    assert!(order[&index] > order[&square] && order[&index] > order[&util]);
    assert_eq!(
        grounding(&world, &index).await,
        BTreeMap::from([
            (square.clone(), Some(format!("summary of {square}"))),
            (util.clone(), Some(format!("summary of {util}"))),
        ])
    );
    assert!(never_offered(&world, &order).await.is_empty());
}

/// `Square` waits for the trait it implements, and its context hands the
/// trait's summary over.
#[tokio::test(flavor = "multi_thread")]
async fn a_type_waits_for_and_is_grounded_in_the_trait_it_implements() {
    require_server("rust");
    let world = Foundation::with_files(rust_files());
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let square = unit(&nodes, "src/square.rs", "Square").core.id.clone();
    let shape = unit(&nodes, "src/shapes.rs", "Shape").core.id.clone();
    assert!(
        !offered_first(&world).await.contains(&square),
        "`Square` was offered before trait `Shape` carried a summary"
    );
    let order = world.drain(|n| format!("summary of {}", n.core.id)).await;
    assert!(order[&square] > order[&shape]);
    assert_eq!(
        grounding(&world, &square).await,
        BTreeMap::from([(shape.clone(), Some(format!("summary of {shape}")))])
    );
    assert!(never_offered(&world, &order).await.is_empty());
}

/// Two barrels forwarding each other form a cycle: each waits on the other,
/// and the frontier still drains to the artifact.
#[tokio::test(flavor = "multi_thread")]
async fn a_re_export_cycle_drains_to_the_artifact() {
    require_server("typescript");
    let files = Files::from([
        ("tsconfig.json".to_owned(), TS_CONFIG.into()),
        (
            "a.ts".to_owned(),
            "export * from \"./b\";\n\nexport function a(): number {\n  return 1;\n}\n".into(),
        ),
        (
            "b.ts".to_owned(),
            "export * from \"./a\";\n\nexport function b(): number {\n  return 2;\n}\n".into(),
        ),
    ]);
    let world = Foundation::with_files(files);
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let (a, b) = (file_node(&nodes, "a.ts"), file_node(&nodes, "b.ts"));
    let edges = world.edges().await;
    let cycle: BTreeSet<(NodeId, NodeId)> = re_exports(&edges)
        .into_iter()
        .map(|(from, to, _)| (from, to))
        .collect();
    assert_eq!(
        cycle,
        BTreeSet::from([(a.clone(), b.clone()), (b.clone(), a.clone())]),
        "precondition: the two files re-export each other"
    );
    let order = world.drain(|n| format!("summary of {}", n.core.id)).await;
    assert_eq!(order.get(&a), order.get(&b), "one cycle, one unit");
    assert!(order.contains_key(&artifact_node_id()));
    assert!(never_offered(&world, &order).await.is_empty());
}

/// A statement naming only keywords, and one naming a module that does not
/// exist, are reported where they are rather than read as "re-exports nothing".
#[tokio::test(flavor = "multi_thread")]
async fn unplaceable_re_exports_are_named_gaps() {
    require_server("rust");
    let mut files = rust_files();
    files.insert(
        "src/lib.rs".to_owned(),
        format!("{RUST_LIB}\npub use crate::*;\npub use missing::Thing;\n").into_bytes(),
    );
    let world = Foundation::with_files(files);
    let report = world.ingest_ok().await;
    let lib = file_node(&world.nodes().await, "src/lib.rs").to_string();
    let line = |needle: &str| {
        let lib = format!("{RUST_LIB}\npub use crate::*;\npub use missing::Thing;\n");
        u32::try_from(lib.lines().position(|l| l == needle).expect("line") + 1).expect("u32")
    };
    assert_eq!(
        report.ingest.re_export_gaps,
        [
            hylla_ingest::ReExportGap {
                node_id: lib.clone(),
                path: "src/lib.rs".into(),
                line: line("pub use crate::*;"),
                name: None,
                reason: hylla_ingest::ReExportGapReason::NoNameToPlace,
            },
            hylla_ingest::ReExportGap {
                node_id: lib,
                path: "src/lib.rs".into(),
                line: line("pub use missing::Thing;"),
                name: Some("Thing".into()),
                reason: hylla_ingest::ReExportGapReason::ServerPlacedNowhere,
            },
        ]
    );
}

/// A gap naming `name` on the one line of `text` holding `needle`.
fn gap_at(
    node_id: &NodeId,
    path: &str,
    text: &str,
    needle: &str,
    name: &str,
    reason: hylla_ingest::ReExportGapReason,
) -> hylla_ingest::ReExportGap {
    let line = text
        .lines()
        .position(|l| l.contains(needle))
        .unwrap_or_else(|| panic!("setup: `{needle}` in {path}"))
        + 1;
    hylla_ingest::ReExportGap {
        node_id: node_id.to_string(),
        path: path.into(),
        line: u32::try_from(line).expect("u32"),
        name: Some(name.into()),
        reason,
    }
}

/// One bad name beside a good one is its own gap; the good one still links.
#[tokio::test(flavor = "multi_thread")]
async fn typescript_one_unplaced_name_among_placed_ones_is_a_gap() {
    require_server("typescript");
    let mut files = typescript_files();
    let index = format!("{TS_INDEX}export {{ double, nothere }} from \"./util\";\n");
    files.insert("index.ts".to_owned(), index.clone().into_bytes());
    let world = Foundation::with_files(files);
    let report = world.ingest_ok().await;
    let nodes = world.nodes().await;
    let from = file_node(&nodes, "index.ts");
    assert_eq!(
        report.ingest.re_export_gaps,
        [gap_at(
            &from,
            "index.ts",
            &index,
            "nothere",
            "nothere",
            hylla_ingest::ReExportGapReason::ServerPlacedNowhere
        )]
    );
    assert_exposes(
        &world,
        "index.ts",
        &[
            ("shapes.ts", Some("Square")),
            ("util.ts", None),
            ("util.ts", Some("double")),
        ],
    )
    .await;
}

/// One bad name beside a good one is its own gap; the good one still links.
#[tokio::test(flavor = "multi_thread")]
async fn python_one_unplaced_name_among_placed_ones_is_a_gap() {
    require_server("python");
    let mut files = python_files();
    let init = format!("{PY_INIT}from .util import double, nothere\n");
    files.insert("pkg/__init__.py".to_owned(), init.clone().into_bytes());
    let world = Foundation::with_files(files);
    let report = world.ingest_ok().await;
    let nodes = world.nodes().await;
    let from = file_node(&nodes, "pkg/__init__.py");
    assert_eq!(
        report.ingest.re_export_gaps,
        [gap_at(
            &from,
            "pkg/__init__.py",
            &init,
            "nothere",
            "nothere",
            hylla_ingest::ReExportGapReason::ServerPlacedNowhere
        )]
    );
    assert_exposes(
        &world,
        "pkg/__init__.py",
        &[
            ("pkg/shapes.py", Some("Square")),
            ("pkg/util.py", None),
            ("pkg/util.py", Some("double")),
        ],
    )
    .await;
}

/// One bad name beside a good one is its own gap; the good one still links.
#[tokio::test(flavor = "multi_thread")]
async fn rust_one_unplaced_name_among_placed_ones_is_a_gap() {
    require_server("rust");
    let lib = "mod util;\n\npub use util::{double, nothere};\n";
    let world = Foundation::with_files(Files::from([
        ("Cargo.toml".to_owned(), RUST_CARGO.into()),
        ("src/lib.rs".to_owned(), lib.into()),
        ("src/util.rs".to_owned(), RUST_UTIL.into()),
    ]));
    let report = world.ingest_ok().await;
    let nodes = world.nodes().await;
    let from = file_node(&nodes, "src/lib.rs");
    assert_eq!(
        report.ingest.re_export_gaps,
        [gap_at(
            &from,
            "src/lib.rs",
            lib,
            "nothere",
            "nothere",
            hylla_ingest::ReExportGapReason::ServerPlacedNowhere
        )]
    );
    assert_exposes(&world, "src/lib.rs", &[("src/util.rs", Some("double"))]).await;
}

/// `self` in a list exposes the module the path names: an edge to its file,
/// beside the placed name and the gap for the unplaced one.
#[tokio::test(flavor = "multi_thread")]
async fn rust_self_in_a_list_exposes_the_module() {
    require_server("rust");
    let lib = "mod util;\n\npub use util::{self, double, nothere};\n";
    let world = Foundation::with_files(Files::from([
        ("Cargo.toml".to_owned(), RUST_CARGO.into()),
        ("src/lib.rs".to_owned(), lib.into()),
        ("src/util.rs".to_owned(), RUST_UTIL.into()),
    ]));
    let report = world.ingest_ok().await;
    let nodes = world.nodes().await;
    let from = file_node(&nodes, "src/lib.rs");
    assert_eq!(
        report.ingest.re_export_gaps,
        [gap_at(
            &from,
            "src/lib.rs",
            lib,
            "nothere",
            "nothere",
            hylla_ingest::ReExportGapReason::ServerPlacedNowhere
        )]
    );
    assert_exposes(
        &world,
        "src/lib.rs",
        &[("src/util.rs", None), ("src/util.rs", Some("double"))],
    )
    .await;
}

/// An alias names what it renames, so an aliased re-export is placed on all
/// three servers: an edge to the renamed unit, no gap.
#[tokio::test(flavor = "multi_thread")]
async fn an_aliased_re_export_is_placed_on_every_server() {
    require_server("typescript");
    require_server("python");
    require_server("rust");
    let ts = Files::from([
        ("tsconfig.json".to_owned(), TS_CONFIG.into()),
        (
            "index.ts".to_owned(),
            "export { double as twice } from \"./util\";\n".into(),
        ),
        ("util.ts".to_owned(), TS_UTIL.into()),
    ]);
    let py = Files::from([
        (
            "pkg/__init__.py".to_owned(),
            "from .util import double as twice\n".into(),
        ),
        ("pkg/util.py".to_owned(), PY_UTIL.into()),
    ]);
    let rs = Files::from([
        ("Cargo.toml".to_owned(), RUST_CARGO.into()),
        (
            "src/lib.rs".to_owned(),
            "mod util;\n\npub use util::double as twice;\n".into(),
        ),
        ("src/util.rs".to_owned(), RUST_UTIL.into()),
    ]);
    for (files, barrel, util) in [
        (ts, "index.ts", "util.ts"),
        (py, "pkg/__init__.py", "pkg/util.py"),
        (rs, "src/lib.rs", "src/util.rs"),
    ] {
        let world = Foundation::with_files(files);
        let report = world.ingest_ok().await;
        assert!(
            report.ingest.re_export_gaps.is_empty(),
            "{:?}",
            report.ingest.re_export_gaps
        );
        assert_exposes(&world, barrel, &[(util, Some("double"))]).await;
    }
}

/// A barrel forwarding itself names the file it is in: a named gap, no edge.
#[tokio::test(flavor = "multi_thread")]
async fn typescript_a_file_re_exporting_itself_is_a_gap() {
    require_server("typescript");
    let mut files = typescript_files();
    let index = format!("{TS_INDEX}export * from \"./index\";\n");
    files.insert("index.ts".to_owned(), index.clone().into_bytes());
    let world = Foundation::with_files(files);
    let report = world.ingest_ok().await;
    let nodes = world.nodes().await;
    let from = file_node(&nodes, "index.ts");
    assert_eq!(
        report.ingest.re_export_gaps,
        [gap_at(
            &from,
            "index.ts",
            &index,
            "./index",
            "./index",
            hylla_ingest::ReExportGapReason::ReExportsItself
        )]
    );
    assert_exposes(
        &world,
        "index.ts",
        &[("shapes.ts", Some("Square")), ("util.ts", None)],
    )
    .await;
}

/// A re-export of an item outside the ingested tree is placed there: no edge,
/// and no gap.
#[tokio::test(flavor = "multi_thread")]
async fn rust_an_external_re_export_is_neither_edge_nor_gap() {
    require_server("rust");
    let world = Foundation::with_files(Files::from([
        ("Cargo.toml".to_owned(), RUST_CARGO.into()),
        (
            "src/lib.rs".to_owned(),
            "pub use std::collections::HashMap;\n\npub fn root() -> u32 {\n    1\n}\n".into(),
        ),
    ]));
    let report = world.ingest_ok().await;
    assert!(
        report.ingest.re_export_gaps.is_empty(),
        "{:?}",
        report.ingest.re_export_gaps
    );
    assert!(
        re_export_pairs(&world.edges().await).is_empty(),
        "an external re-export has no node to link to"
    );
}

/// tsserver answers a name `./util` does not export with the statement itself:
/// that places it nowhere, so it is a gap, not a silent drop.
#[tokio::test(flavor = "multi_thread")]
async fn typescript_a_name_the_module_does_not_export_is_a_gap() {
    require_server("typescript");
    let mut files = typescript_files();
    let index = format!("{TS_INDEX}export {{ nothere }} from \"./util\";\n");
    files.insert("index.ts".to_owned(), index.clone().into_bytes());
    let world = Foundation::with_files(files);
    let report = world.ingest_ok().await;
    let line = index
        .lines()
        .position(|l| l.contains("nothere"))
        .expect("line")
        + 1;
    assert_eq!(
        report.ingest.re_export_gaps,
        [hylla_ingest::ReExportGap {
            node_id: file_node(&world.nodes().await, "index.ts").to_string(),
            path: "index.ts".into(),
            line: u32::try_from(line).expect("u32"),
            name: Some("nothere".into()),
            reason: hylla_ingest::ReExportGapReason::ServerPlacedNowhere,
        }]
    );
    assert_exposes(
        &world,
        "index.ts",
        &[("shapes.ts", Some("Square")), ("util.ts", None)],
    )
    .await;
}

/// A re-export of an item in an inline module elsewhere in the same file is a
/// real target: linked, no gap.
#[tokio::test(flavor = "multi_thread")]
async fn rust_a_same_file_inline_module_target_is_an_edge() {
    require_server("rust");
    let world = Foundation::with_files(Files::from([
        ("Cargo.toml".to_owned(), RUST_CARGO.into()),
        (
            "src/lib.rs".to_owned(),
            "pub use inner::Thing;\n\nmod inner {\n    pub struct Thing;\n}\n".into(),
        ),
    ]));
    let report = world.ingest_ok().await;
    assert!(
        report.ingest.re_export_gaps.is_empty(),
        "{:?}",
        report.ingest.re_export_gaps
    );
    let nodes = world.nodes().await;
    assert_eq!(
        re_export_pairs(&world.edges().await),
        BTreeSet::from([(
            file_node(&nodes, "src/lib.rs"),
            unit(&nodes, "src/lib.rs", "Thing").core.id.clone()
        )]),
    );
}

/// Commits `files` with `edit` applied to `path` and re-ingests.
async fn reingest_with(world: &Foundation, path: &str, edit: impl Fn(&str) -> String) {
    let mut files = world.git.files(BRANCH);
    let bytes = files.get_mut(path).expect("setup: file present");
    let text = String::from_utf8(bytes.clone()).expect("setup: utf8");
    let changed = edit(&text);
    assert_ne!(text, changed, "setup: edit to {path} applied");
    *bytes = changed.into_bytes();
    world.git.commit(BRANCH, None, files, "edit");
    world.git.checkout(BRANCH);
    world.ingest_ok().await;
}

/// A change to what a barrel binds re-summarises the barrel though its own
/// bytes did not move; a module the change never touched keeps its summary.
/// Dropping the re-export then closes its edge.
#[tokio::test(flavor = "multi_thread")]
async fn re_ingest_re_summarises_a_barrel_and_retires_a_dropped_re_export() {
    require_server("python");
    let world = Foundation::with_files(python_files());
    world.ingest_ok().await;
    world.drain(|n| format!("summary of {}", n.core.id)).await;

    reingest_with(&world, "pkg/shapes.py", |t| {
        t.replace("self.side * self.side", "self.side ** 2")
    })
    .await;
    let nodes = world.nodes().await;
    let init = file_node(&nodes, "pkg/__init__.py");
    let util = unit(&nodes, "pkg/util.py", "double");
    let owes =
        |id: &NodeId| needs_resummary(nodes.iter().find(|n| &n.core.id == id).expect("node"));
    assert!(
        owes(&init),
        "`__init__.py` kept a summary of what it no longer binds"
    );
    assert!(
        !needs_resummary(util),
        "an untouched module lost its summary"
    );

    reingest_with(&world, "pkg/__init__.py", |t| {
        t.replace("from . import util\n", "")
    })
    .await;
    let nodes = world.nodes().await;
    let util_file = file_node(&nodes, "pkg/util.py");
    assert!(
        !re_exports(&world.edges().await)
            .iter()
            .any(|(from, to, _)| from == &init && to == &util_file),
        "the dropped re-export is still open at HEAD"
    );
}

/// A change to a trait re-summarises its implementor, in another file whose
/// bytes did not move; removing the impl closes the `implements` edge.
#[tokio::test(flavor = "multi_thread")]
async fn re_ingest_re_summarises_an_implementor_and_retires_a_dropped_impl() {
    require_server("rust");
    let world = Foundation::with_files(rust_files());
    world.ingest_ok().await;
    world.drain(|n| format!("summary of {}", n.core.id)).await;

    reingest_with(&world, "src/shapes.rs", |t| {
        t.replace(
            "pub trait Shape {",
            "/// Anything with an area.\npub trait Shape {",
        )
    })
    .await;
    let nodes = world.nodes().await;
    let square = unit(&nodes, "src/square.rs", "Square");
    let double = unit(&nodes, "src/util.rs", "double");
    assert!(
        needs_resummary(square),
        "`Square` kept a summary of a trait that changed"
    );
    assert!(
        !needs_resummary(double),
        "an untouched unit lost its summary"
    );
    let square = square.core.id.clone();
    let implements = |edges: &[hylla_model::Edge]| {
        edges
            .iter()
            .any(|e| e.from == square && e.relation_kind.as_deref() == Some("implements"))
    };
    assert!(
        implements(&world.edges().await),
        "precondition: `Square` implements `Shape`"
    );

    reingest_with(&world, "src/square.rs", |t| {
        let at = t
            .find("impl Shape for Square")
            .expect("setup: impl present");
        t[..at].to_owned()
    })
    .await;
    assert!(
        !implements(&world.edges().await),
        "the dropped impl's `implements` edge is still open at HEAD"
    );
}
