//! Viewer replies keep display rows and navigation on one storage revision.

use crate::dto::GraphViewEdge;
use crate::{GraphExclusions, GraphNode, GraphView};
use hylla_storage::{
    GraphWindowCursor, GraphWindowEdgeClass, GraphWindowPosition, GraphWindowQuery,
    GraphWindowSize, ReadContext, Storage,
};
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Position {
    First,
    Next(GraphWindowCursor),
    AtId(hylla_model::NodeId),
    Window(GraphWindowCursor),
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Query {
    pub scope: hylla_model::Scope,
    #[serde(default)]
    pub kinds: Vec<String>,
    pub position: Position,
    pub edge_after: Option<GraphWindowCursor>,
    #[serde(default)]
    pub edge_class: GraphWindowEdgeClass,
}

#[derive(Debug, Clone, Serialize)]
pub struct Navigation {
    pub counts: hylla_storage::GraphWindowCounts,
    pub window: GraphWindowCursor,
    pub next: Option<GraphWindowCursor>,
    pub edge_next: Option<GraphWindowCursor>,
    pub edge_class: GraphWindowEdgeClass,
    pub window_size: GraphWindowSize,
}

#[derive(Serialize)]
pub struct Reply {
    pub graph: crate::compact_graph::CompactGraphView,
    pub navigation: Navigation,
}

pub async fn read(
    storage: &dyn Storage,
    query: Query,
    policy: hylla_settings::GraphReads,
    context: ReadContext,
) -> Result<Reply, hylla_storage::GraphWindowError> {
    let window_size = match policy.window_size {
        hylla_settings::GraphWindowSize::WholeCorpus => GraphWindowSize::WholeCorpus,
        hylla_settings::GraphWindowSize::Nodes(size) => GraphWindowSize::Nodes(size),
    };
    let selection = hylla_storage::DisplayQuery {
        scope: query.scope,
        exclude_kinds: if query.kinds.is_empty() {
            crate::DECL_LEVEL_EXCLUDED_KINDS
                .iter()
                .map(|kind| (*kind).into())
                .collect()
        } else {
            vec![]
        },
        include_kinds: query.kinds,
    };
    let position = match query.position {
        Position::First => GraphWindowPosition::First,
        Position::Next(cursor) => GraphWindowPosition::Next(cursor),
        Position::AtId(id) => GraphWindowPosition::AtId(id),
        Position::Window(cursor) => GraphWindowPosition::Window(cursor),
    };
    let window = storage
        .graph_window(
            GraphWindowQuery {
                selection,
                window_size,
                position,
                edge_page_size: policy.edge_page_size,
                edge_after: query.edge_after,
                edge_class: query.edge_class,
            },
            context,
        )
        .await?;
    let counts = window.counts;
    let nodes = window
        .nodes
        .into_iter()
        .map(|node| GraphNode {
            id: node.id,
            name: node.name,
            kind: node.kind,
            has_children: node.has_children,
            enriched: node.enriched,
        })
        .collect::<Vec<_>>();
    let edges = window
        .edges
        .into_iter()
        .map(|edge| GraphViewEdge {
            from: edge.from,
            to: edge.to,
            edge_family: edge.edge_family,
            relation_kind: edge.relation_kind.map(|kind| kind.to_string()),
        })
        .collect::<Vec<_>>();
    let graph = GraphView {
        node_total: nodes.len() as u64,
        edge_total: edges.len() as u64,
        truncated: window.next.is_some() || window.edge_next.is_some(),
        excluded: GraphExclusions {
            nodes: counts.raw_nodes - counts.included_nodes,
            nodes_by_kind: counts.excluded_by_kind.clone(),
            edges_dangling_filtered: counts.filtered_edges,
            edges_dangling_unresolved: counts.unresolved_edges,
        },
        nodes,
        edges,
        concept_groups: window
            .concept_groups
            .into_iter()
            .map(|group| hylla_search::analytics::ConceptGroup {
                concept_id: group.concept_id,
                slug: group.slug,
                summary: group.summary,
                members: group.members,
            })
            .collect(),
    };
    Ok(Reply {
        graph: crate::compact_graph::CompactGraphView(graph),
        navigation: Navigation {
            counts,
            window: window.window,
            next: window.next,
            edge_next: window.edge_next,
            edge_class: query.edge_class,
            window_size,
        },
    })
}
