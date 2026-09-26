//! Every byte of every fixture file lives in exactly one leaf piece, reached
//! from the file's per-file holder over spanned `contains` edges in ordinal
//! order (DL-351 item 4).
//! Interstitial pieces keep their ids when their file's bytes do not change.

mod support;

use std::collections::{BTreeMap, BTreeSet};

use hylla_model::{ContainsSpan, Edge, EdgeFamily, Node, NodeId};
use support::*;

const INTERSTITIAL: &str = "code.interstitial";

/// `(span, child)` of every spanned `contains` edge out of `parent`, in
/// ordinal order.
fn pieces<'a>(edges: &'a [Edge], parent: &NodeId) -> Vec<(ContainsSpan, &'a NodeId)> {
    let mut out: Vec<(ContainsSpan, &NodeId)> = edges
        .iter()
        .filter(|e| e.edge_family == EdgeFamily::Contains && &e.from == parent)
        .filter_map(|e| e.span.map(|s| (s, &e.to)))
        .collect();
    out.sort_by_key(|(s, _)| s.ordinal);
    out
}

/// Walks `id`'s pieces depth first, checking each container is tiled
/// front to back over `[start, end)`, and appends every leaf's bytes. Returns
/// the number of spanned pieces reached. A `file.Source` holder holds its whole
/// file, so it stands as its own leaf only when it contains nothing at all; a
/// file with any `contains` child must be tiled by spanned ones.
fn walk(
    by_id: &BTreeMap<&NodeId, &Node>,
    edges: &[Edge],
    id: &NodeId,
    (start, end): (u64, u64),
    out: &mut String,
    faults: &mut Vec<String>,
) -> usize {
    let kids = pieces(edges, id);
    if kids.is_empty() {
        let node = by_id.get(id);
        if node.is_some_and(|n| n.core.kind == "file.Source") {
            let children = edges
                .iter()
                .filter(|e| e.edge_family == EdgeFamily::Contains && &e.from == id)
                .count();
            if children > 0 {
                faults.push(format!(
                    "file {id} has {children} contains children and no spanned piece"
                ));
                return 0;
            }
            match node.and_then(|n| n.core.content.as_deref()) {
                Some(text) => out.push_str(text),
                None => faults.push(format!("file {id} carries no content")),
            }
            return 0;
        }
        match node.and_then(|n| n.core.content.as_deref()) {
            Some(text) => out.push_str(text),
            None => faults.push(format!("leaf {id} carries no content")),
        }
        return 1;
    }
    let mut leaves = 0;
    let mut cursor = start;
    for (expected, (span, child)) in kids.iter().enumerate() {
        if span.ordinal as usize != expected {
            faults.push(format!(
                "{id}: ordinal {} where {expected} was due",
                span.ordinal
            ));
        }
        if span.start != cursor {
            faults.push(format!(
                "{id}: piece {child} starts at {} not {cursor}",
                span.start
            ));
        }
        leaves += walk(by_id, edges, child, (span.start, span.end), out, faults);
        cursor = span.end;
    }
    if cursor != end {
        faults.push(format!(
            "{id}: pieces end at {cursor}, container ends at {end}"
        ));
    }
    leaves
}

#[tokio::test(flavor = "multi_thread")]
async fn pieces_tile_every_fixture_file_exactly() {
    let world = Foundation::new();
    world.ingest_ok().await;
    let nodes = world.nodes().await;
    let edges = world.edges().await;
    let by_id: BTreeMap<&NodeId, &Node> = nodes.iter().map(|n| (&n.core.id, n)).collect();
    let files = world.git.ingested_files(BRANCH);
    let mut languages = BTreeSet::new();
    let mut wrong = BTreeMap::new();
    let mut reached: BTreeMap<String, usize> = BTreeMap::new();
    for (path, bytes) in &files {
        let file_id = hylla_model::NodeIdBuilder::new(&artifact())
            .segment(path.clone())
            .build();
        let Some(file) = by_id.get(&file_id) else {
            wrong.insert(path.clone(), vec![format!("no file node {file_id}")]);
            continue;
        };
        assert_eq!(
            file.core.kind, "file.Source",
            "precondition: {path} has a per-file holder"
        );
        let ext = path.rsplit('.').next().unwrap_or_default().to_owned();
        languages.insert(ext.clone());
        let mut rebuilt = String::new();
        let mut faults = Vec::new();
        let len = u64::try_from(bytes.len()).expect("setup: file size fits u64");
        let leaves = walk(
            &by_id,
            &edges,
            &file_id,
            (0, len),
            &mut rebuilt,
            &mut faults,
        );
        *reached.entry(ext.clone()).or_insert(0) += leaves;
        if rebuilt.as_bytes() != bytes.as_slice() {
            faults.push(format!(
                "rebuilt {} bytes of {}",
                rebuilt.len(),
                bytes.len()
            ));
        }
        if !faults.is_empty() {
            wrong.insert(format!("{path} [.{ext}]"), faults);
        }
    }
    for ext in ["rs", "py", "ts", "js", "go", "json", "toml"] {
        assert!(
            languages.contains(ext),
            "precondition: fixture covers .{ext}: {languages:?}"
        );
    }
    assert!(
        wrong.is_empty(),
        "fixture files not tiled by their pieces: {wrong:#?}"
    );
    let unpieced: Vec<&String> = reached
        .iter()
        .filter(|(_, n)| **n == 0)
        .map(|(ext, _)| ext)
        .collect();
    assert!(
        unpieced.is_empty(),
        "no spanned piece reached for language(s) {unpieced:?}: {reached:?}"
    );
    assert!(
        nodes.iter().any(|n| n.core.kind == INTERSTITIAL),
        "no interstitial piece was built"
    );
}

/// `(id, span, content)` of every interstitial piece in `file`.
fn interstitials(
    nodes: &[Node],
    edges: &[Edge],
    file: &str,
) -> BTreeSet<(String, u64, u64, String)> {
    let spans: BTreeMap<&NodeId, ContainsSpan> = edges
        .iter()
        .filter_map(|e| e.span.map(|s| (&e.to, s)))
        .collect();
    nodes
        .iter()
        .filter(|n| n.core.kind == INTERSTITIAL && file_of(n).is_some_and(|f| f.ends_with(file)))
        .map(|n| {
            let span = spans[&n.core.id];
            (
                n.core.id.as_str().to_owned(),
                span.start,
                span.end,
                n.core.content.clone().unwrap_or_default(),
            )
        })
        .collect()
}

#[tokio::test(flavor = "multi_thread")]
async fn interstitial_ids_survive_reingest_when_bytes_are_unchanged() {
    const EDITED: &str = "python/pkg/report.py";
    const UNTOUCHED: &str = "rust/src/shapes.rs";
    let world = Foundation::new();
    world.ingest_ok().await;
    let before_nodes = world.nodes().await;
    let before_edges = world.edges().await;
    let before = interstitials(&before_nodes, &before_edges, UNTOUCHED);
    assert!(
        !before.is_empty(),
        "precondition: {UNTOUCHED} has interstitial pieces"
    );
    let edited_before = interstitials(&before_nodes, &before_edges, EDITED);

    let mut files = world.git.files(BRANCH);
    let report = files.get_mut(EDITED).expect("setup: fixture has report.py");
    let mut text = String::from_utf8(report.clone()).expect("setup: utf8");
    text.insert_str(0, "# leading comment\n\n");
    *report = text.into_bytes();
    world.git.commit(BRANCH, None, files, "edit report.py");
    world.git.checkout(BRANCH);
    // The clean-tree check misreads this harness's rewritten checkout (U6's
    // `branch::` test); the bytes ingested are the committed ones either way.
    world
        .ingest_with(BRANCH, true)
        .await
        .unwrap_or_else(|e| panic!("precondition: re-ingest failed: {e:#}"));

    let after_nodes = world.nodes().await;
    let after_edges = world.edges().await;
    assert_eq!(
        before,
        interstitials(&after_nodes, &after_edges, UNTOUCHED),
        "unchanged file's interstitial pieces changed across re-ingest"
    );
    assert_ne!(
        edited_before,
        interstitials(&after_nodes, &after_edges, EDITED),
        "precondition: the edit moved {EDITED}'s interstitial bytes"
    );
}
