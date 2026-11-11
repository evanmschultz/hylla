//! Opt-in open-window attribution through the real read-only storage adapter.

use hylla_model::{ArtifactRef, EdgeQuery, NodeQuery, Scope};
use hylla_storage_sqlite::SqliteStorage;
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};

#[derive(Default, Serialize)]
struct Counts {
    nodes: u64,
    edges: u64,
}

#[derive(Clone)]
struct Attribution {
    file: String,
    extension: String,
    top: String,
    kind: String,
}

#[derive(Default, Serialize)]
struct Report {
    totals: Counts,
    by_extension: BTreeMap<String, Counts>,
    by_top_directory: BTreeMap<String, Counts>,
    by_node_kind: BTreeMap<String, Counts>,
    by_file: BTreeMap<String, Counts>,
    by_extension_and_kind: BTreeMap<String, BTreeMap<String, Counts>>,
    directory_groups: BTreeMap<String, Counts>,
}

impl Report {
    fn count(&mut self, at: &Attribution, edge: bool) {
        let buckets = [
            &mut self.totals,
            self.by_extension.entry(at.extension.clone()).or_default(),
            self.by_top_directory.entry(at.top.clone()).or_default(),
            self.by_node_kind.entry(at.kind.clone()).or_default(),
            self.by_file.entry(at.file.clone()).or_default(),
            self.by_extension_and_kind
                .entry(at.extension.clone())
                .or_default()
                .entry(at.kind.clone())
                .or_default(),
        ];
        for bucket in buckets {
            if edge {
                bucket.edges += 1;
            } else {
                bucket.nodes += 1;
            }
        }
        for directory in ["docs/", "docs/evidence/"] {
            let bucket = self
                .directory_groups
                .entry(directory.to_owned())
                .or_default();
            if at.file.starts_with(directory) {
                if edge {
                    bucket.edges += 1;
                } else {
                    bucket.nodes += 1;
                }
            }
        }
    }
}

#[tokio::test]
#[ignore = "requires explicit throwaway corpus path, artifact, branch and expected totals"]
async fn open_window_rows_by_file_type() {
    let input = |key| std::env::var(key).unwrap_or_else(|_| panic!("declare {key}"));
    let database = input("HYLLA_MEASURE_CORPUS");
    let artifact = input("HYLLA_MEASURE_ARTIFACT");
    let branch = input("HYLLA_MEASURE_BRANCH");
    let expected_nodes: u64 = input("HYLLA_MEASURE_EXPECT_NODES").parse().unwrap();
    let expected_edges: u64 = input("HYLLA_MEASURE_EXPECT_EDGES").parse().unwrap();
    let store = SqliteStorage::open_read_only(&database, hylla_model::GraphRole::Corpus)
        .await
        .expect("open existing corpus read-only");
    let scope = Scope::Artifact(ArtifactRef::new(&artifact, &branch).expect("artifact ref"));
    let mut report = Report::default();
    let mut locations = HashMap::new();
    let page_size = std::num::NonZeroU32::new(1024).unwrap();
    let node_query = NodeQuery {
        scope: Some(scope.clone()),
        ..NodeQuery::default()
    };
    let mut cursor = None;
    loop {
        let page = store
            .nodes_page(node_query.clone(), page_size, cursor)
            .await
            .expect("node page");
        for node in page.items {
            let file = node
                .core
                .locator
                .as_ref()
                .map(|at| at.file_path.as_str())
                .unwrap_or("<unlocated>");
            let path = std::path::Path::new(file);
            let at = Attribution {
                file: file.to_owned(),
                extension: if file == "<unlocated>" {
                    file.to_owned()
                } else {
                    path.extension()
                        .and_then(|s| s.to_str())
                        .map(|s| format!(".{s}"))
                        .unwrap_or_else(|| "<no-extension>".to_owned())
                },
                top: if file == "<unlocated>" {
                    file.to_owned()
                } else if file.contains('/') {
                    file.split('/').next().unwrap().to_owned()
                } else {
                    "<root>".to_owned()
                },
                kind: node.core.kind.to_string(),
            };
            report.count(&at, false);
            assert!(
                locations.insert(node.core.id, at).is_none(),
                "duplicate open node ID"
            );
        }
        cursor = page.next_cursor;
        if !page.truncated {
            break;
        }
        assert!(cursor.is_some(), "truncated node page has no cursor");
    }
    let edge_query = EdgeQuery {
        scope: Some(scope),
        ..EdgeQuery::default()
    };
    let mut cursor = None;
    loop {
        let page = store
            .edges_page(edge_query.clone(), page_size, cursor)
            .await
            .expect("edge page");
        for edge in page.items {
            let at = locations
                .get(&edge.from)
                .expect("open edge source must be an open artifact node");
            report.count(at, true);
        }
        cursor = page.next_cursor;
        if !page.truncated {
            break;
        }
        assert!(cursor.is_some(), "truncated edge page has no cursor");
    }
    let mut files: Vec<_> = report
        .by_file
        .iter()
        .filter(|(file, _)| file.as_str() != "<unlocated>")
        .collect();
    files.sort_by(|(a, left), (b, right)| right.nodes.cmp(&left.nodes).then_with(|| a.cmp(b)));
    let top_files: Vec<_> = files
        .iter()
        .take(20)
        .map(|(file, counts)| serde_json::json!({"file":file,"counts":counts}))
        .collect();
    let output = std::path::PathBuf::from(input("HYLLA_MEASURE_OUTPUT"));
    std::fs::create_dir_all(&output).expect("measurement output directory");
    let sections = [
        (
            "totals",
            serde_json::json!({"totals":report.totals,"artifact":artifact,"branch":branch,"edge_attribution":"source node","shares":"located rows only; unlocated anchors excluded"}),
        ),
        (
            "by-extension",
            serde_json::to_value(&report.by_extension).unwrap(),
        ),
        (
            "by-top-directory",
            serde_json::to_value(&report.by_top_directory).unwrap(),
        ),
        (
            "docs",
            serde_json::to_value(&report.directory_groups).unwrap(),
        ),
        (
            "kind-by-extension",
            serde_json::to_value(&report.by_extension_and_kind).unwrap(),
        ),
        (
            "unlocated-by-kind",
            serde_json::to_value(report.by_extension_and_kind.get("<unlocated>")).unwrap(),
        ),
        ("per-file", serde_json::to_value(&report.by_file).unwrap()),
        (
            "top-files",
            serde_json::json!({"files":top_files,"omitted":files.len().saturating_sub(top_files.len())}),
        ),
    ];
    for (name, section) in sections {
        let path = output.join(format!("{name}.json"));
        let file = std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&path)
            .expect("create new measurement section; never overwrite evidence");
        serde_json::to_writer_pretty(file, &section).expect("write measurement section");
        println!("INGEST_ROW_SECTION {}", path.display());
    }
    println!(
        "INGEST_ROW_MEASURE {}",
        serde_json::json!({
            "artifact":artifact,"branch":branch,"database":database,
            "window":"open","edge_attribution":"source node locator and kind",
            "attribution_limit":"File groups use locators only. Locator-less anchors remain <unlocated>; file-type shares do not include their construction cost. by_extension_and_kind includes the unlocated-by-kind breakdown.",
            "totals":report.totals,"by_extension":report.by_extension,
            "by_top_directory":report.by_top_directory,"by_node_kind":report.by_node_kind,
            "by_file":report.by_file,"by_extension_and_kind":report.by_extension_and_kind,
            "directory_groups":report.directory_groups,"directory_groups_overlap":true,
            "top_files":top_files,"top_files_total":files.len(),
            "top_files_omitted":files.len().saturating_sub(top_files.len())
        })
    );
    assert_eq!(
        report.totals.nodes, expected_nodes,
        "open node total differs from ingest receipt"
    );
    assert_eq!(
        report.totals.edges, expected_edges,
        "open edge total differs from ingest receipt"
    );
    for groups in [
        &report.by_extension,
        &report.by_top_directory,
        &report.by_node_kind,
        &report.by_file,
    ] {
        assert_eq!(
            groups.values().map(|c| c.nodes).sum::<u64>(),
            expected_nodes
        );
        assert_eq!(
            groups.values().map(|c| c.edges).sum::<u64>(),
            expected_edges
        );
    }
}
