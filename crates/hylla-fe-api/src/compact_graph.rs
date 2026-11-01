//! Lossless graph transport without a second full node or edge vector.

use crate::GraphView;
use serde::{Serialize, Serializer, ser::SerializeStruct};
use std::collections::BTreeMap;

/// Owns the selected graph until serialization; this is not a retention bound.
pub struct CompactGraphView(pub GraphView);

struct Nodes<'a> {
    view: &'a GraphView,
    ids: &'a BTreeMap<&'a str, usize>,
}

impl Serialize for Nodes<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.view.nodes.iter().map(|node| {
            (
                self.ids[node.id.as_str()],
                &node.name,
                &node.kind,
                node.has_children,
                node.enriched,
            )
        }))
    }
}

struct Edges<'a> {
    view: &'a GraphView,
    ids: &'a BTreeMap<&'a str, usize>,
    relations: &'a BTreeMap<(&'a str, Option<&'a str>), usize>,
}

impl Serialize for Edges<'_> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.view.edges.iter().map(|edge| {
            (
                self.ids[edge.from.as_str()],
                self.ids[edge.to.as_str()],
                self.relations[&(edge.edge_family.as_str(), edge.relation_kind.as_deref())],
            )
        }))
    }
}

impl Serialize for CompactGraphView {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let view = &self.0;
        let mut ids = BTreeMap::new();
        let mut identities = Vec::new();
        // Endpoints absent from the drawn nodes still carry their exact identity.
        for id in view.nodes.iter().map(|node| node.id.as_str()).chain(
            view.edges
                .iter()
                .flat_map(|edge| [edge.from.as_str(), edge.to.as_str()]),
        ) {
            if let std::collections::btree_map::Entry::Vacant(entry) = ids.entry(id) {
                entry.insert(identities.len());
                identities.push(id);
            }
        }
        let mut relations = BTreeMap::new();
        let mut relation_table = Vec::new();
        for edge in &view.edges {
            let key = (edge.edge_family.as_str(), edge.relation_kind.as_deref());
            if let std::collections::btree_map::Entry::Vacant(entry) = relations.entry(key) {
                entry.insert(relation_table.len());
                relation_table.push(key);
            }
        }
        let mut wire = serializer.serialize_struct("CompactGraphView", 9)?;
        wire.serialize_field("ids", &identities)?;
        wire.serialize_field("relations", &relation_table)?;
        wire.serialize_field("nodes", &Nodes { view, ids: &ids })?;
        wire.serialize_field(
            "edges",
            &Edges {
                view,
                ids: &ids,
                relations: &relations,
            },
        )?;
        wire.serialize_field("node_total", &view.node_total)?;
        wire.serialize_field("edge_total", &view.edge_total)?;
        wire.serialize_field("truncated", &view.truncated)?;
        wire.serialize_field("excluded", &view.excluded)?;
        wire.serialize_field("concept_groups", &view.concept_groups)?;
        wire.end()
    }
}
