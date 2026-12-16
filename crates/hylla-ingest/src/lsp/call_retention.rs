//! Keep known calls when the server leaves a declaration unanswered.

use std::collections::{HashMap, HashSet};

use hylla_model::{Edge, Node, NodeId, Snapshot};

use super::calls::{CallEdges, calls_edge};
use super::imports::enclosing_text;
use super::symbols::{ByLanguage, piece_span, pieces_of};
use crate::ask_again::{FilteredPass, prior_edges_of};

/// Call sites can belong to a later piece or a nested unit without its own query.
pub(super) fn missed_sources(
    languages: &ByLanguage,
    mut sources: HashSet<NodeId>,
) -> HashSet<NodeId> {
    if sources.is_empty() {
        return sources;
    }
    for (_, units) in languages
        .values()
        .flat_map(|language| language.files.values())
    {
        let mut pieces = Vec::new();
        for unit in units {
            if sources.contains(&unit.id) {
                pieces.extend(pieces_of(units, &unit.id, piece_span));
            }
        }
        if pieces.is_empty() {
            continue;
        }
        sources.extend(pieces);
        for unit in units.iter().filter(|u| !u.queryable || u.name_at.is_none()) {
            let owner = units
                .iter()
                .filter(|u| {
                    (u.queryable && u.name_at.is_some() || sources.contains(&u.id))
                        && u.start <= unit.start
                        && unit.end <= u.end
                })
                .max_by_key(|u| u.depth);
            if owner.is_some_and(|u| sources.contains(&u.id)) {
                sources.insert(unit.id.clone());
            }
        }
    }
    sources
}

impl CallEdges {
    /// Merge prior calls from unchanged sources with any partial answers.
    pub(crate) fn retain_known(
        &mut self,
        prior: &HashMap<NodeId, Node>,
        prior_edges: &[Edge],
        nodes: &[Node],
        edges: &[Edge],
        version: Snapshot,
    ) {
        if self.missed.is_empty() || prior.is_empty() {
            return;
        }
        let mut sources = std::mem::take(&mut self.gap_sources);
        let current: HashMap<_, _> = nodes.iter().map(|node| (&node.core.id, node)).collect();
        let base = enclosing_text(&sources, prior_edges, |id| prior.get(id));
        let candidate = enclosing_text(&sources, edges, |id| current.get(id).copied());
        sources.retain(|id| {
            let Some((old, now)) = prior.get(id).zip(current.get(id)) else {
                return false;
            };
            let Some((a, b)) = old.core.locator.as_ref().zip(now.core.locator.as_ref()) else {
                return false;
            };
            old.core.kind == now.core.kind
                && old.core.content == now.core.content
                && a.file_path == b.file_path
                && a.region_hash == b.region_hash
                && (a.file_raw_hash == b.file_raw_hash || base.agrees(&candidate, id))
        });
        if sources.is_empty() {
            return;
        }
        for id in &sources {
            let known = &prior[id].core.external_calls;
            if !known.is_empty() {
                let calls = self.external.entry(id.clone()).or_default();
                calls.extend_from_slice(known);
                calls.sort_unstable();
                calls.dedup();
            }
        }
        let redirected = crate::ask_again::changed_re_export_targets(prior_edges, |id| {
            let Some((old, now)) = prior.get(id).zip(current.get(id)) else {
                return true;
            };
            !matches!((&old.core.locator, &now.core.locator), (Some(a), Some(b))
                if a.file_path == b.file_path && a.file_raw_hash == b.file_raw_hash)
        });
        for edge in prior_edges_of(FilteredPass::Calls, prior_edges) {
            if sources.contains(&edge.from)
                && current.contains_key(&edge.to)
                && !redirected.contains(&edge.to)
            {
                self.edges.push(calls_edge(
                    edge.from.clone(),
                    edge.to.clone(),
                    &edge.scope,
                    version,
                ));
            }
        }
        self.edges
            .sort_unstable_by(|a, b| (&a.from, &a.to).cmp(&(&b.from, &b.to)));
        self.edges.dedup_by(|a, b| a.from == b.from && a.to == b.to);
    }
}
