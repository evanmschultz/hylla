use hylla_model::{ChangeSet, Edge, Node, Scope, SnapshotWindow, WorkEditPosition};

macro_rules! work_edit {
    ($($fields:tt)*) => {{
        let batch = crate::work_edit::Fixture { $($fields)* };
        assert!(batch.evict_file_paths.is_empty(), "WORK has no ingest eviction");
        crate::work_edit::changeset(batch.scope, batch.nodes, batch.edges)
    }};
}

pub struct Fixture {
    pub scope: Scope,
    pub nodes: Vec<Node>,
    pub edges: Vec<Edge>,
    pub evict_file_paths: Vec<camino::Utf8PathBuf>,
}

/// Imported WORK fixtures retain their edit windows, not corpus ingest provenance.
pub fn changeset(
    scope: Scope,
    mut nodes: Vec<Node>,
    mut edges: Vec<Edge>,
) -> ChangeSet<WorkEditPosition> {
    let operation = |window: SnapshotWindow| window.version_end.unwrap_or(window.version_start);
    let edit = nodes
        .iter()
        .map(|node| operation(node.version))
        .chain(edges.iter().map(|edge| operation(edge.version)))
        .next()
        .expect("a WORK fixture needs an explicit edit");
    for node in &mut nodes {
        assert_eq!(operation(node.version), edit, "one WORK edit per batch");
        node.axes = WorkEditPosition::windows(node.version).expect("WORK node window");
    }
    for edge in &mut edges {
        assert_eq!(operation(edge.version), edit, "one WORK edit per batch");
        edge.axes = WorkEditPosition::windows(edge.version).expect("WORK edge window");
    }
    ChangeSet {
        scope,
        position: WorkEditPosition { edit },
        nodes,
        edges,
        evict_file_paths: Vec::new(),
    }
}
