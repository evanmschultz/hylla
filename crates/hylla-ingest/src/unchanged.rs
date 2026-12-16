//! Leaves the rows a re-ingest would write identically where they are.
//!
//! A row restated with the bytes it already holds would close its open window
//! and open an identical one: no fact changes, yet every row is rewritten and
//! every window churns, so an unchanged tree costs a whole graph's writes. A
//! row that is identical stays open instead, and only what changed is written
//! (the work is counted, and an unchanged re-ingest writes none).
//!
//! Eviction is per walked file, so a file is kept or restated WHOLE: kept only
//! when every node under it is identical to its open row and no open node
//! under it is missing from the candidate. Any other file is restated as
//! before, every node and every outbound edge, because the store retires a
//! restated node's outbound edges the batch does not carry. A node under no
//! walked file is kept on the same test alone.
//!
//! A node may keep its bytes while its outbound edges change: a language
//! server finds another call, or a callee goes away. Such a node keeps its row
//! and its file stays kept. Only its new and changed edges are written, and
//! each edge it no longer declares is written closed at the candidate
//! snapshot, from its own open row's start, so the store closes that row in
//! place. This is the store's own rule for a restated node: a dropped edge is
//! closed only when its kind is in `INGEST_OWNED_OUTBOUND_KINDS`, the kinds
//! this ingest writes from the node. Every other kind (a retraction verb, a
//! finding, a concept edge) is written by another surface:
//! it stays open, and the node and its file stay kept. A drop whose window
//! cannot close forward restates the node with its file as before.
//!
//! A node whose dependency changed is restated though its own row is
//! identical when its open row holds a summary: the summary no longer holds,
//! so it owes a new generation and a new row id. One that holds no summary
//! keeps its row. Which nodes those are is the carry-over's answer, handed
//! in, so the keep and the summary carry-over never disagree.

use std::collections::{HashMap, HashSet};

use camino::Utf8PathBuf;
use hylla_model::{
    ChangeSet, Edge, EmbeddingEligibility, EmbeddingIneligibleReason, INGEST_OWNED_OUTBOUND_KINDS,
    Node, NodeId, Snapshot, SnapshotWindow, evict_id_bounds,
};

use crate::report::UnchangedReport;

/// Drops from `cs` every node and edge identical to its open row in
/// `previous` / `previous_edges` (the open graph at the ingest's base), and
/// every walked file whose rows are all kept from `cs.evict_file_paths`.
/// A kept node whose outbound edges changed keeps its row: its new and
/// changed edges stay in `cs`, and each edge of an ingest-owned kind it no
/// longer declares is added closed at `at`, the candidate snapshot; a dropped
/// edge of any other kind stays open.
///
/// `previous_edges` are every edge of the artifact at that base;
/// `restated` names the nodes that owe a new generation whatever their row
/// holds, so neither they nor their files are kept.
pub fn keep_unchanged(
    cs: &mut ChangeSet,
    previous: &HashMap<NodeId, Node>,
    previous_edges: &[Edge],
    restated: &HashSet<NodeId>,
    at: Snapshot,
) -> UnchangedReport {
    keep_unchanged_for_candidate(cs, previous, previous_edges, restated, at, false)
}

/// On replay, a base edge closed by this same candidate must compare as it
/// did before the candidate wrote the successor edge.
pub(crate) fn keep_unchanged_for_candidate(
    cs: &mut ChangeSet,
    previous: &HashMap<NodeId, Node>,
    previous_edges: &[Edge],
    restated: &HashSet<NodeId>,
    at: Snapshot,
    replay: bool,
) -> UnchangedReport {
    let Some(artifact) = cs.scope.artifact().cloned() else {
        return UnchangedReport::default();
    };
    if previous.is_empty() {
        return UnchangedReport::default();
    }

    // Each walked file's two id roots, so a node finds the file whose
    // eviction reaches it by its id as the store does, locator-less or not.
    let mut root_of: HashMap<String, usize> = HashMap::new();
    let mut by_path: HashMap<&Utf8PathBuf, usize> = HashMap::new();
    for (index, path) in cs.evict_file_paths.iter().enumerate() {
        let bounds = evict_id_bounds(&artifact, path);
        root_of.insert(bounds.exact_primary.as_str().to_owned(), index);
        root_of.insert(bounds.exact_content_anchor.as_str().to_owned(), index);
        by_path.insert(path, index);
    }
    let owners = |node: &Node| -> Vec<usize> {
        let mut found = Vec::new();
        if let Some(index) = node
            .core
            .locator
            .as_ref()
            .and_then(|locator| by_path.get(&locator.file_path))
        {
            found.push(*index);
        }
        let id = node.core.id.as_str();
        let ends = id
            .match_indices('/')
            .map(|(cut, _)| cut)
            .chain(std::iter::once(id.len()));
        for end in ends {
            if let Some(index) = root_of.get(&id[..end])
                && !found.contains(index)
            {
                found.push(*index);
            }
        }
        found
    };

    // The base's outbound edges: those open there, and those a first attempt
    // of this candidate closed at it, so a retry decides as that attempt did.
    let mut before: HashMap<&NodeId, Vec<&Edge>> = HashMap::new();
    for edge in previous_edges
        .iter()
        .filter(|edge| edge.version.snapshot_end.is_none_or(|end| end == at))
    {
        before.entry(&edge.from).or_default().push(edge);
    }
    let mut after: HashMap<&NodeId, Vec<usize>> = HashMap::new();
    for (index, edge) in cs.edges.iter().enumerate() {
        after.entry(&edge.from).or_default().push(index);
    }

    // What each candidate node's outbound edges need, or `None` when the
    // node must be restated with its file.
    let outbound = |id: &NodeId| -> Option<Outbound> {
        let old: HashMap<EdgeKey<'_>, &Edge> = before
            .get(id)
            .map(|edges| edges.iter().map(|edge| (edge_key(edge), *edge)).collect())
            .unwrap_or_default();
        let new: &[usize] = after.get(id).map(Vec::as_slice).unwrap_or_default();
        let mut outcome = Outbound::default();
        let mut declared: HashSet<EdgeKey<'_>> = HashSet::new();
        for index in new {
            let edge = &cs.edges[*index];
            let key = edge_key(edge);
            declared.insert(key);
            if old
                .get(&key)
                .is_some_and(|prior| (prior.version.is_open() || replay) && same_edge(prior, edge))
            {
                outcome.identical.push(*index);
            }
        }
        let mut gone: Vec<&Edge> = old
            .iter()
            .filter(|(key, _)| !declared.contains(*key))
            .map(|(_, edge)| *edge)
            .collect();
        gone.sort_by(|a, b| edge_key(a).cmp(&edge_key(b)));
        for prior in gone {
            // The store's rule for a restated node: it closes a dropped
            // outbound edge only of an ingest-owned kind, and leaves every
            // other kind open, so the kept node does the same.
            if !ingest_owned(prior) {
                continue;
            }
            let window = SnapshotWindow::open(prior.version.snapshot_start)
                .close(at)
                .ok()?;
            outcome.closes.push(Edge {
                version: window,
                ..prior.clone()
            });
        }
        Some(outcome)
    };
    let plans: Vec<Option<Outbound>> = cs
        .nodes
        .iter()
        .map(|node| {
            let same_row = !restated.contains(&node.core.id)
                && previous.get(&node.core.id).is_some_and(|prior| {
                    prior.version.is_open()
                        && prior.core == node.core
                        && prior.enrichment == node.enrichment
                });
            if same_row {
                outbound(&node.core.id)
            } else {
                None
            }
        })
        .collect();

    // A file is restated whole when a row under it changed, appeared, or
    // went missing. A node whose row is identical leaves its file kept,
    // whatever its outbound edges did.
    let mut changed = vec![false; cs.evict_file_paths.len()];
    let candidate_ids: HashSet<&NodeId> = cs.nodes.iter().map(|n| &n.core.id).collect();
    let mut node_owners: Vec<Vec<usize>> = Vec::with_capacity(cs.nodes.len());
    for (node, plan) in cs.nodes.iter().zip(&plans) {
        let files = owners(node);
        if plan.is_none() {
            for index in &files {
                changed[*index] = true;
            }
        }
        node_owners.push(files);
    }
    for prior in previous.values() {
        if prior.version.is_closed() || candidate_ids.contains(&prior.core.id) {
            continue;
        }
        for index in owners(prior) {
            changed[index] = true;
        }
    }

    let mut kept = Vec::with_capacity(cs.nodes.len());
    let mut identical: HashSet<usize> = HashSet::new();
    let mut closes: Vec<Edge> = Vec::new();
    for (plan, files) in plans.into_iter().zip(&node_owners) {
        let keep = files.iter().all(|index| !changed[*index]);
        match plan {
            Some(plan) if keep => {
                identical.extend(plan.identical);
                closes.extend(plan.closes);
                kept.push(true);
            }
            _ => kept.push(false),
        }
    }

    let files_before = cs.evict_file_paths.len();
    let nodes_before = cs.nodes.len();
    let mut keep_path = changed.into_iter();
    cs.evict_file_paths
        .retain(|_| keep_path.next().expect("one flag per walked file"));
    let mut keep_node = kept.into_iter();
    cs.nodes
        .retain(|_| !keep_node.next().expect("one flag per candidate node"));
    let mut index = 0;
    cs.edges.retain(|_| {
        let written = !identical.contains(&index);
        index += 1;
        written
    });
    cs.edges.extend(closes);

    UnchangedReport {
        files: count(files_before - cs.evict_file_paths.len()),
        nodes: count(nodes_before - cs.nodes.len()),
        edges: count(identical.len()),
    }
}

/// What a kept node's outbound edges write: none of its identical ones,
/// and each one it no longer declares, closed.
#[derive(Default)]
struct Outbound {
    /// The candidate edges identical to their open row, by index.
    identical: Vec<usize>,
    /// The open rows of the edges the node no longer declares, closed.
    closes: Vec<Edge>,
}

/// The candidate nodes that would be kept with an open row whose kind is
/// never embedded: a lock file, refused by its kind however much text it
/// holds. An older build embedded lock files, so such a row may still hold a
/// vector; each one the store says holds one is restated, which closes it.
/// Every other ineligible row either never had text to embed or is decided by
/// the embedding declaration, which already settles whether any row is kept.
pub fn never_embedded_with_open_rows(
    candidate: &[Node],
    previous: &HashMap<NodeId, Node>,
) -> Vec<NodeId> {
    candidate
        .iter()
        .filter(|node| {
            matches!(
                node.core.embedding_eligibility(),
                EmbeddingEligibility::Ineligible(EmbeddingIneligibleReason::LockFile)
            )
        })
        .filter(|node| {
            previous
                .get(&node.core.id)
                .is_some_and(|prior| prior.version.is_open())
        })
        .map(|node| node.core.id.clone())
        .collect()
}

fn count(n: usize) -> u64 {
    u64::try_from(n).expect("usize count fits the u64 wire width")
}

/// The columns that name one edge in the store, its window aside: from, to,
/// family and relation kind.
type EdgeKey<'a> = (&'a str, &'a str, &'a str, &'a str);

/// Reads an edge's [`EdgeKey`], with no relation kind stored as the empty
/// string, as the store keeps it.
fn edge_key(edge: &Edge) -> EdgeKey<'_> {
    (
        edge.from.as_str(),
        edge.to.as_str(),
        edge.edge_family.as_str(),
        edge.relation_kind.as_deref().unwrap_or(""),
    )
}

/// Whether `edge`'s family and relation kind are in
/// [`INGEST_OWNED_OUTBOUND_KINDS`], matched as the store matches them: no
/// relation kind is the empty string.
fn ingest_owned(edge: &Edge) -> bool {
    let (_, _, family, kind) = edge_key(edge);
    INGEST_OWNED_OUTBOUND_KINDS
        .iter()
        .any(|&(owned_family, owned_kind)| owned_family == family && owned_kind == kind)
}

/// Every stored field but the window.
fn same_edge(a: &Edge, b: &Edge) -> bool {
    edge_key(a) == edge_key(b)
        && a.scope == b.scope
        && a.algo_provenance == b.algo_provenance
        && a.confidence.to_bits() == b.confidence.to_bits()
        && a.confidence_tier == b.confidence_tier
        && a.veracity.map(f32::to_bits) == b.veracity.map(f32::to_bits)
        && a.span == b.span
}

#[cfg(test)]
mod tests {
    use hylla_model::{
        ArtifactRef, ConfidenceTier, EdgeFamily, NodeCore, NodeIdBuilder, Scope, Snapshot,
        SnapshotWindow,
    };

    use super::*;

    fn artifact() -> ArtifactRef {
        ArtifactRef::new("example/unchanged", "main").expect("artifact")
    }

    fn id(path: &str) -> NodeId {
        NodeIdBuilder::new(&artifact()).segment(path).build()
    }

    /// A node under `path`'s file by its id alone: locator-less, as the
    /// store's id-family eviction reaches it.
    fn node(path: &str, content: &str, at: i64) -> Node {
        Node {
            core: NodeCore {
                id: id(path),
                scope: Scope::Artifact(artifact()),
                kind: "code.Function".into(),
                name: path.rsplit('/').next().expect("name").into(),
                content: Some(content.to_owned()),
                ..NodeCore::default()
            },
            version: SnapshotWindow::open(Snapshot::new(at)),
            enrichment: None,
            position: None,
        }
    }

    fn calls(from: &str, to: &str, at: i64) -> Edge {
        Edge {
            from: id(from),
            to: id(to),
            edge_family: EdgeFamily::DependsOn,
            relation_kind: Some("calls".into()),
            scope: Scope::Artifact(artifact()),
            algo_provenance: "test".into(),
            confidence: 1.0,
            confidence_tier: ConfidenceTier::Extracted,
            veracity: None,
            version: SnapshotWindow::open(Snapshot::new(at)),
            span: None,
        }
    }

    /// The prior graph: `a.rs/f` calls `b.rs/g`, at snapshot 1.
    fn prior() -> (HashMap<NodeId, Node>, Vec<Edge>) {
        let nodes = [
            node("a.rs/f", "fn f() { g() }", 1),
            node("b.rs/g", "fn g() {}", 1),
        ];
        (
            nodes.into_iter().map(|n| (n.core.id.clone(), n)).collect(),
            vec![calls("a.rs/f", "b.rs/g", 1)],
        )
    }

    fn candidate(g_body: &str) -> ChangeSet {
        ChangeSet {
            scope: Scope::Artifact(artifact()),
            evict_file_paths: vec!["a.rs".into(), "b.rs".into()],
            nodes: vec![
                node("a.rs/f", "fn f() { g() }", 2),
                node("b.rs/g", g_body, 2),
            ],
            edges: vec![calls("a.rs/f", "b.rs/g", 2)],
        }
    }

    #[test]
    fn an_identical_candidate_keeps_every_row_and_evicts_no_file() {
        let (nodes, edges) = prior();
        let mut cs = candidate("fn g() {}");
        let kept = keep_unchanged(&mut cs, &nodes, &edges, &HashSet::new(), at(2));
        assert_eq!(
            kept,
            UnchangedReport {
                files: 2,
                nodes: 2,
                edges: 1
            }
        );
        assert!(cs.nodes.is_empty() && cs.edges.is_empty() && cs.evict_file_paths.is_empty());
    }

    #[test]
    fn a_changed_file_is_restated_whole_and_the_rest_is_kept() {
        let (nodes, edges) = prior();
        let mut cs = candidate("fn g() { 1 }");
        let kept = keep_unchanged(&mut cs, &nodes, &edges, &HashSet::new(), at(2));
        assert_eq!(
            kept,
            UnchangedReport {
                files: 1,
                nodes: 1,
                edges: 1
            }
        );
        assert_eq!(cs.evict_file_paths, [Utf8PathBuf::from("b.rs")]);
        let ids: Vec<&str> = cs.nodes.iter().map(|n| n.core.id.as_str()).collect();
        assert_eq!(ids, [id("b.rs/g").as_str()]);
        assert!(cs.edges.is_empty(), "f's call is unchanged: {:?}", cs.edges);
    }

    /// The candidate snapshot of [`candidate`].
    fn at(snapshot: i64) -> Snapshot {
        Snapshot::new(snapshot)
    }

    /// A node whose own row is identical keeps it when only its outbound edges
    /// change, and so does its file: the call it no longer makes is written
    /// closed from its open row's start, the call it makes now is written
    /// open, and the call it still makes is kept.
    #[test]
    fn an_edge_change_keeps_the_node_and_writes_only_that_edge() {
        let (nodes, mut edges) = prior();
        edges.push(calls("a.rs/f", "b.rs/h", 1));
        let mut cs = candidate("fn g() {}");
        cs.edges.push(calls("a.rs/f", "b.rs/k", 2));
        let kept = keep_unchanged(&mut cs, &nodes, &edges, &HashSet::new(), at(2));
        assert_eq!(
            kept,
            UnchangedReport {
                files: 2,
                nodes: 2,
                edges: 1
            }
        );
        assert!(
            cs.nodes.is_empty() && cs.evict_file_paths.is_empty(),
            "{cs:?}"
        );
        let mut dropped = calls("a.rs/f", "b.rs/h", 1);
        dropped.version = closed(1, 2);
        assert_eq!(cs.edges, [calls("a.rs/f", "b.rs/k", 2), dropped]);
    }

    /// An edge whose identity stays but whose stored fields change is written
    /// open; the store closes its old row at the new one's start. The node
    /// keeps its row.
    #[test]
    fn a_changed_edge_is_written_and_its_node_kept() {
        let (nodes, edges) = prior();
        let mut cs = candidate("fn g() {}");
        cs.edges[0].confidence = 0.5;
        keep_unchanged(&mut cs, &nodes, &edges, &HashSet::new(), at(2));
        assert!(
            cs.nodes.is_empty() && cs.evict_file_paths.is_empty(),
            "{cs:?}"
        );
        let mut changed = calls("a.rs/f", "b.rs/g", 2);
        changed.confidence = 0.5;
        assert_eq!(cs.edges, [changed]);
    }

    /// A kept node's dropped edge is closed in place when the store's own rule
    /// for a restated node would close it, an ingest-owned kind, and left open
    /// when that rule keeps it, any other kind such as a finding. Either
    /// way the node keeps its row and its file stays kept.
    #[test]
    fn a_dropped_edge_closes_in_place_only_when_its_kind_is_ingest_owned() {
        let flags = |to: &str, start: i64| {
            let mut edge = calls("a.rs/f", to, start);
            edge.relation_kind = Some("flags".into());
            edge
        };
        let closed_call = |to: &str| {
            let mut edge = calls("a.rs/f", to, 1);
            edge.version = closed(1, 2);
            edge
        };
        // Each case: its name, the prior edges it adds, whether the candidate
        // drops its call to g, the edges it adds, and the edges written.
        struct Case {
            name: &'static str,
            prior: Vec<Edge>,
            drops_call: bool,
            declared: Vec<Edge>,
            written: Vec<Edge>,
        }
        let cases = [
            Case {
                name: "an owned edge beside another of its kind",
                prior: vec![calls("a.rs/f", "b.rs/h", 1)],
                drops_call: false,
                declared: vec![],
                written: vec![closed_call("b.rs/h")],
            },
            Case {
                name: "the last owned edge of its kind",
                prior: vec![],
                drops_call: true,
                declared: vec![],
                written: vec![closed_call("b.rs/g")],
            },
            Case {
                name: "a finding edge the candidate does not declare",
                prior: vec![flags("b.rs/h", 1)],
                drops_call: false,
                declared: vec![],
                written: vec![],
            },
            Case {
                name: "a finding edge beside another declared one",
                prior: vec![flags("b.rs/h", 1), flags("b.rs/k", 1)],
                drops_call: false,
                declared: vec![flags("b.rs/k", 2)],
                written: vec![],
            },
        ];
        for Case {
            name,
            prior: prior_edges,
            drops_call,
            declared,
            written,
        } in cases
        {
            let (nodes, mut edges) = prior();
            edges.extend(prior_edges);
            let mut cs = candidate("fn g() {}");
            if drops_call {
                cs.edges.clear();
            }
            cs.edges.extend(declared);
            keep_unchanged(&mut cs, &nodes, &edges, &HashSet::new(), at(2));
            assert!(
                cs.nodes.is_empty() && cs.evict_file_paths.is_empty(),
                "{name}: the node and its file are kept: {cs:?}"
            );
            assert_eq!(cs.edges, written, "{name}");
        }
    }

    /// A dropped edge whose window cannot close forward is no close the node
    /// can write, so the node is restated with its file and the store decides.
    #[test]
    fn a_drop_whose_window_cannot_close_restates_its_node_and_file() {
        let (nodes, mut edges) = prior();
        edges.push(calls("a.rs/f", "b.rs/h", 2));
        let mut cs = candidate("fn g() {}");
        keep_unchanged(&mut cs, &nodes, &edges, &HashSet::new(), at(2));
        assert_eq!(cs.evict_file_paths, [Utf8PathBuf::from("a.rs")], "{cs:?}");
        let ids: Vec<&str> = cs.nodes.iter().map(|n| n.core.id.as_str()).collect();
        assert_eq!(ids, [id("a.rs/f").as_str()]);
        assert!(
            cs.edges.iter().all(|edge| edge.version.is_open()),
            "a restated node writes no closed edge: {:?}",
            cs.edges
        );
    }

    /// A retry of the candidate reads the base again, where its first attempt
    /// closed the dropped edge at the candidate snapshot: it writes that same
    /// closed row, so it writes what the first attempt wrote.
    #[test]
    fn a_retry_writes_the_close_its_first_attempt_wrote() {
        let (nodes, mut edges) = prior();
        let mut dropped = calls("a.rs/f", "b.rs/h", 1);
        dropped.version = closed(1, 2);
        edges.push(dropped.clone());
        let mut cs = candidate("fn g() {}");
        keep_unchanged(&mut cs, &nodes, &edges, &HashSet::new(), at(2));
        assert!(
            cs.nodes.is_empty() && cs.evict_file_paths.is_empty(),
            "{cs:?}"
        );
        assert_eq!(cs.edges, [dropped]);
    }

    /// An edge change on a node whose file is restated for another reason is
    /// written as that restatement: every node and open edge, no closed one.
    #[test]
    fn an_edge_change_in_a_restated_file_is_written_with_the_file() {
        let (mut nodes, mut edges) = prior();
        let extra = node("a.rs/e", "fn e() {}", 1);
        nodes.insert(extra.core.id.clone(), extra);
        edges.push(calls("a.rs/f", "b.rs/h", 1));
        let mut cs = candidate("fn g() {}");
        cs.nodes.push(node("a.rs/e", "fn e() { 1 }", 2));
        keep_unchanged(&mut cs, &nodes, &edges, &HashSet::new(), at(2));
        assert_eq!(cs.evict_file_paths, [Utf8PathBuf::from("a.rs")]);
        let ids: Vec<&str> = cs.nodes.iter().map(|n| n.core.id.as_str()).collect();
        assert_eq!(ids, [id("a.rs/f").as_str(), id("a.rs/e").as_str()]);
        assert_eq!(cs.edges, [calls("a.rs/f", "b.rs/g", 2)]);
    }

    /// A node gone from a file restates that file, so its eviction retires it;
    /// the file's identical nodes are written with it, or that same eviction
    /// would retire them too and the graph would lose them.
    #[test]
    fn a_node_missing_from_its_file_restates_the_file() {
        let (mut nodes, mut edges) = prior();
        let extra = node("b.rs/h", "fn h() {}", 1);
        nodes.insert(extra.core.id.clone(), extra);
        // `g` calls a sibling that stays, so its file's restatement must carry
        // the call too: the store retires what a restated node leaves out.
        let kept_sibling = node("b.rs/k", "fn k() {}", 1);
        nodes.insert(kept_sibling.core.id.clone(), kept_sibling);
        edges.push(calls("b.rs/g", "b.rs/k", 1));
        let mut cs = candidate("fn g() {}");
        cs.nodes.push(node("b.rs/k", "fn k() {}", 2));
        cs.edges.push(calls("b.rs/g", "b.rs/k", 2));
        let kept = keep_unchanged(&mut cs, &nodes, &edges, &HashSet::new(), at(2));
        assert_eq!(cs.evict_file_paths, [Utf8PathBuf::from("b.rs")]);
        let ids: Vec<&str> = cs.nodes.iter().map(|n| n.core.id.as_str()).collect();
        assert_eq!(
            ids,
            [id("b.rs/g").as_str(), id("b.rs/k").as_str()],
            "every identical node of the restated file is written"
        );
        assert_eq!(cs.edges, [calls("b.rs/g", "b.rs/k", 2)], "with its calls");
        assert_eq!(
            kept,
            UnchangedReport {
                files: 1,
                nodes: 1,
                edges: 1
            }
        );
    }

    /// A node the carry-over names restated — its dependency changed — is
    /// written though its own row and edges are identical, and so is its file.
    #[test]
    fn a_restated_dependant_is_written_with_its_file() {
        let (nodes, edges) = prior();
        let mut cs = candidate("fn g() {}");
        let restated: HashSet<NodeId> = [id("a.rs/f")].into_iter().collect();
        keep_unchanged(&mut cs, &nodes, &edges, &restated, at(2));
        assert_eq!(cs.evict_file_paths, [Utf8PathBuf::from("a.rs")]);
        let ids: Vec<&str> = cs.nodes.iter().map(|n| n.core.id.as_str()).collect();
        assert_eq!(ids, [id("a.rs/f").as_str()]);
        assert_eq!(cs.edges, [calls("a.rs/f", "b.rs/g", 2)]);
    }

    /// A summary that differs from the open row's is a different row, even
    /// where nothing names the node restated.
    #[test]
    fn a_node_whose_summary_differs_is_written() {
        let (mut nodes, edges) = prior();
        let f = nodes.get_mut(&id("a.rs/f")).expect("f");
        f.enrichment = Some(hylla_model::Enrichment {
            algo_provenance: "test".into(),
            algo_version: "v1".into(),
            review_due: false,
            last_reviewed_at: None,
            review_pass: 1,
            status: hylla_model::EnrichmentStatus::Enriched,
            summary: "calls g".into(),
        });
        let mut cs = candidate("fn g() {}");
        keep_unchanged(&mut cs, &nodes, &edges, &HashSet::new(), at(2));
        let ids: Vec<&str> = cs.nodes.iter().map(|n| n.core.id.as_str()).collect();
        assert_eq!(ids, [id("a.rs/f").as_str()]);
    }

    /// Only a lock file node with an open prior row is asked about: code is
    /// embedded under the declaration, and a lock file new to this ingest or
    /// whose prior row is closed holds no vector to close.
    #[test]
    fn only_a_lock_file_with_an_open_prior_row_is_asked_about() {
        let lock = |path: &str, at: i64| {
            let mut n = node(path, "[[package]]", at);
            n.core.kind = "build.Lockfile.Cargo".into();
            n
        };
        let cases: [(&str, Node, Option<Node>, bool); 4] = [
            (
                "open lock",
                lock("Cargo.lock", 2),
                Some(lock("Cargo.lock", 1)),
                true,
            ),
            ("new lock", lock("Cargo.lock", 2), None, false),
            (
                "closed lock",
                lock("Cargo.lock", 2),
                Some({
                    let mut prior = lock("Cargo.lock", 0);
                    prior.version = closed(0, 1);
                    prior
                }),
                false,
            ),
            (
                "code",
                node("a.rs/f", "fn f() {}", 2),
                Some(node("a.rs/f", "fn f() {}", 1)),
                false,
            ),
        ];
        for (name, candidate, prior, asked) in cases {
            let previous: HashMap<NodeId, Node> =
                prior.into_iter().map(|n| (n.core.id.clone(), n)).collect();
            let found = never_embedded_with_open_rows(std::slice::from_ref(&candidate), &previous);
            assert_eq!(
                found == [candidate.core.id.clone()],
                asked,
                "{name}: {found:?}"
            );
        }
    }

    /// A first ingest has no prior rows, so nothing is kept.
    #[test]
    fn a_first_ingest_keeps_nothing() {
        let mut cs = candidate("fn g() {}");
        let kept = keep_unchanged(&mut cs, &HashMap::new(), &[], &HashSet::new(), at(2));
        assert_eq!(kept, UnchangedReport::default());
        assert_eq!(cs.nodes.len(), 2);
    }

    /// A window opened at `start` and closed at `end`.
    fn closed(start: i64, end: i64) -> SnapshotWindow {
        SnapshotWindow::open(Snapshot::new(start))
            .close(Snapshot::new(end))
            .expect("the end is after the start")
    }

    /// A closed prior edge is no part of a node's outbound set: beside the
    /// open call it leaves the node identical, and every row is kept.
    #[test]
    fn a_closed_prior_edge_is_left_out_of_the_outbound_comparison() {
        let (nodes, mut edges) = prior();
        let mut retired = calls("a.rs/f", "b.rs/h", 0);
        retired.version = closed(0, 1);
        edges.push(retired);
        let mut cs = candidate("fn g() {}");
        let kept = keep_unchanged(&mut cs, &nodes, &edges, &HashSet::new(), at(2));
        assert_eq!(
            kept,
            UnchangedReport {
                files: 2,
                nodes: 2,
                edges: 1
            }
        );
        assert!(cs.nodes.is_empty() && cs.edges.is_empty() && cs.evict_file_paths.is_empty());
    }

    /// A closed prior row is no open row to stay: its identical candidate is
    /// written with its file, and the node whose prior row is open is kept.
    #[test]
    fn a_closed_prior_row_restates_its_identical_candidate() {
        let (mut nodes, edges) = prior();
        nodes.get_mut(&id("b.rs/g")).expect("g").version = closed(0, 1);
        let mut cs = candidate("fn g() {}");
        let kept = keep_unchanged(&mut cs, &nodes, &edges, &HashSet::new(), at(2));
        assert_eq!(
            kept,
            UnchangedReport {
                files: 1,
                nodes: 1,
                edges: 1
            }
        );
        assert_eq!(cs.evict_file_paths, [Utf8PathBuf::from("b.rs")]);
        let ids: Vec<&str> = cs.nodes.iter().map(|n| n.core.id.as_str()).collect();
        assert_eq!(ids, [id("b.rs/g").as_str()]);
        assert!(cs.edges.is_empty(), "f's call is unchanged: {:?}", cs.edges);
    }

    /// A closed prior row the candidate does not carry is not missing from its
    /// file, so the file is kept; the same row open restates the file.
    #[test]
    fn a_closed_prior_row_absent_from_the_candidate_restates_no_file() {
        let (mut nodes, edges) = prior();
        let mut retired = node("b.rs/h", "fn h() {}", 0);
        retired.version = closed(0, 1);
        nodes.insert(retired.core.id.clone(), retired);
        let mut cs = candidate("fn g() {}");
        let kept = keep_unchanged(&mut cs, &nodes, &edges, &HashSet::new(), at(2));
        assert_eq!(
            kept,
            UnchangedReport {
                files: 2,
                nodes: 2,
                edges: 1
            }
        );
        assert!(cs.nodes.is_empty() && cs.edges.is_empty() && cs.evict_file_paths.is_empty());

        let reopened = nodes.get_mut(&id("b.rs/h")).expect("h");
        reopened.version = SnapshotWindow::open(Snapshot::new(1));
        let mut cs = candidate("fn g() {}");
        keep_unchanged(&mut cs, &nodes, &edges, &HashSet::new(), at(2));
        assert_eq!(cs.evict_file_paths, [Utf8PathBuf::from("b.rs")]);
    }
}
