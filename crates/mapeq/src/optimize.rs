//! The two-level optimizer: local moves plus aggregation, over a flow network whose units are
//! either graph nodes or modules.
//!
//! One objective serves both uses. A module with exit flow `e` partitioned into parts `c`, each
//! with exit flow `q_c` and codebook weight `p_c`, costs
//! `plogp(e + Σq_c) - 2 Σ plogp(q_c) + Σ plogp(q_c + p_c)` plus terms no move can change. When the
//! units are nodes, `p_c` is the parts' visit rate and this is the two-level map equation. When
//! the units are modules, `p_c` is the parts' summed entry flow and this is the cost of adding
//! one level of modules above them.
//!
//! Determinism comes from order alone: units are visited ascending, ties go to the candidate
//! whose smallest member is smallest, and every sum walks a fixed order. Termination comes from
//! construction: a pass visits each unit once; a pass is kept only when the exactly recomputed
//! objective strictly decreases, and the partitions are finite; each aggregation strictly
//! reduces the unit count.

use std::collections::{BTreeMap, BTreeSet};

use crate::Graph;
use crate::codelength::{exit_flow, plogp};
use crate::tree::Node;

#[derive(Debug, Clone)]
pub(crate) struct Net {
    /// Codebook weight each unit brings to a part.
    weight: Vec<f64>,
    /// Flow from the unit to outside the module being partitioned.
    outside: Vec<f64>,
    /// Flow between units, ascending by neighbour, symmetric, no self entries.
    links: Vec<Vec<(usize, f64)>>,
    /// Total flow leaving each unit.
    leave: Vec<f64>,
    /// Exit flow of the module being partitioned.
    parent_exit: f64,
}

impl Net {
    fn new(
        weight: Vec<f64>,
        outside: Vec<f64>,
        links: Vec<Vec<(usize, f64)>>,
        parent_exit: f64,
    ) -> Self {
        let leave = outside
            .iter()
            .zip(&links)
            .map(|(&o, l)| o + l.iter().map(|&(_, w)| w).sum::<f64>())
            .collect();
        Self {
            weight,
            outside,
            links,
            leave,
            parent_exit,
        }
    }

    fn len(&self) -> usize {
        self.weight.len()
    }

    /// Units are the graph nodes in `members` (ascending); weights are visit rates.
    pub(crate) fn of_nodes<K>(graph: &Graph<K>, members: &[usize], parent_exit: f64) -> Self {
        let total = graph.total();
        let mut weight = Vec::with_capacity(members.len());
        let mut outside = Vec::with_capacity(members.len());
        let mut links = Vec::with_capacity(members.len());
        for &i in members {
            weight.push(graph.strength(i) / total);
            let mut out = 0.0;
            let mut row = Vec::new();
            for &(j, w) in graph.neighbours(i) {
                match members.binary_search(&j) {
                    Ok(pos) => row.push((pos, w / total)),
                    Err(_) => out += w,
                }
            }
            outside.push(out / total);
            links.push(row);
        }
        Self::new(weight, outside, links, parent_exit)
    }

    /// Units are `children` (in order); weights are their exit flows, which is what a codebook
    /// one level up spends on entering them.
    pub(crate) fn of_modules<K>(graph: &Graph<K>, children: &[Node], parent_exit: f64) -> Self {
        let total = graph.total();
        let member_sets: Vec<Vec<usize>> = children.iter().map(Node::members).collect();
        let mut owner: Vec<(usize, usize)> = member_sets
            .iter()
            .enumerate()
            .flat_map(|(c, m)| m.iter().map(move |&i| (i, c)))
            .collect();
        owner.sort_unstable();
        let owner_of = |i: usize| {
            owner
                .binary_search_by_key(&i, |&(n, _)| n)
                .ok()
                .map(|pos| owner[pos].1)
        };

        let mut weight = Vec::with_capacity(children.len());
        let mut outside = Vec::with_capacity(children.len());
        let mut links = Vec::with_capacity(children.len());
        for (c, members) in member_sets.iter().enumerate() {
            weight.push(exit_flow(graph, members));
            let mut out = 0.0;
            let mut row: BTreeMap<usize, f64> = BTreeMap::new();
            for &i in members {
                for &(j, w) in graph.neighbours(i) {
                    match owner_of(j) {
                        Some(d) if d == c => {}
                        Some(d) => *row.entry(d).or_insert(0.0) += w,
                        None => out += w,
                    }
                }
            }
            outside.push(out / total);
            links.push(row.into_iter().map(|(d, w)| (d, w / total)).collect());
        }
        Self::new(weight, outside, links, parent_exit)
    }

    /// One unit per part of `labels`, parts ordered by smallest member.
    fn aggregate(&self, labels: &[usize]) -> (Self, Vec<usize>) {
        let mut slot = vec![usize::MAX; self.len()];
        let mut count = 0;
        for &label in labels {
            if slot[label] == usize::MAX {
                slot[label] = count;
                count += 1;
            }
        }
        let map: Vec<usize> = labels.iter().map(|&l| slot[l]).collect();
        let mut weight = vec![0.0; count];
        let mut outside = vec![0.0; count];
        let mut rows: Vec<BTreeMap<usize, f64>> = vec![BTreeMap::new(); count];
        for u in 0..self.len() {
            let m = map[u];
            weight[m] += self.weight[u];
            outside[m] += self.outside[u];
            for &(v, w) in &self.links[u] {
                if map[v] != m {
                    *rows[m].entry(map[v]).or_insert(0.0) += w;
                }
            }
        }
        let links = rows.into_iter().map(|r| r.into_iter().collect()).collect();
        (Self::new(weight, outside, links, self.parent_exit), map)
    }

    /// Exact objective of a canonical labelling: parts in ascending label order, members
    /// ascending, links ascending. Depends on the labelling alone, never on how it was reached.
    fn objective(&self, labels: &[usize]) -> f64 {
        let parts = parts_of(labels);
        let mut entered = 0.0;
        let mut exits_term = 0.0;
        let mut usage_term = 0.0;
        for part in &parts {
            let mut p = 0.0;
            let mut q = 0.0;
            for &u in part {
                p += self.weight[u];
                q += self.outside[u];
                for &(v, w) in &self.links[u] {
                    if labels[v] != labels[u] {
                        q += w;
                    }
                }
            }
            entered += q;
            exits_term += plogp(q);
            usage_term += plogp(q + p);
        }
        plogp(self.parent_exit + entered) - 2.0 * exits_term + usage_term
    }

    /// Single-unit moves, from `labels`, until a pass no longer strictly lowers the objective.
    fn local_moves(&self, labels: Vec<usize>) -> Vec<usize> {
        let n = self.len();
        let mut labels = canonical(&labels);
        let mut best = self.objective(&labels);
        let mut touched: Vec<usize> = Vec::new();
        let mut mark = vec![false; n];
        let mut w_to = vec![0.0; n];
        loop {
            let start = labels.clone();
            let mut members: Vec<BTreeSet<usize>> = vec![BTreeSet::new(); n];
            for (u, &l) in labels.iter().enumerate() {
                members[l].insert(u);
            }
            let (mut flow, mut exit) = (vec![0.0; n], vec![0.0; n]);
            for (l, set) in members.iter().enumerate() {
                for &u in set {
                    flow[l] += self.weight[u];
                    exit[l] += self.outside[u];
                    for &(v, w) in &self.links[u] {
                        if labels[v] != l {
                            exit[l] += w;
                        }
                    }
                }
            }
            let mut entered: f64 = (0..n)
                .filter(|&l| !members[l].is_empty())
                .map(|l| exit[l])
                .sum();
            let pe = self.parent_exit;
            let mut moved = false;

            for u in 0..n {
                let a = labels[u];
                for &(v, w) in &self.links[u] {
                    let b = labels[v];
                    if !mark[b] {
                        mark[b] = true;
                        touched.push(b);
                    }
                    w_to[b] += w;
                }
                let alone = members[a].len() == 1;
                let w_a = if mark[a] { w_to[a] } else { 0.0 };
                let (t_u, p_u) = (self.leave[u], self.weight[u]);
                let qa = if alone {
                    0.0
                } else {
                    exit[a] - t_u + 2.0 * w_a
                };
                let pa = if alone { 0.0 } else { flow[a] - p_u };

                let mut candidates: Vec<(usize, usize)> = touched
                    .iter()
                    .filter(|&&b| b != a)
                    .map(|&b| (*members[b].first().unwrap_or(&usize::MAX), b))
                    .collect();
                candidates.sort_unstable();
                let mut choice: Option<(usize, f64, f64, f64)> = None;
                let mut gain = 0.0;
                for &(_, b) in &candidates {
                    let qb = exit[b] + t_u - 2.0 * w_to[b];
                    let pb = flow[b] + p_u;
                    let entered_new = entered - exit[a] - exit[b] + qa + qb;
                    let delta = plogp(pe + entered_new)
                        - plogp(pe + entered)
                        - 2.0 * (plogp(qa) + plogp(qb) - plogp(exit[a]) - plogp(exit[b]))
                        + (plogp(qa + pa) + plogp(qb + pb)
                            - plogp(exit[a] + flow[a])
                            - plogp(exit[b] + flow[b]));
                    if delta < gain {
                        gain = delta;
                        choice = Some((b, qb, pb, entered_new));
                    }
                }
                if let Some((b, qb, pb, entered_new)) = choice {
                    exit[a] = qa;
                    flow[a] = pa;
                    exit[b] = qb;
                    flow[b] = pb;
                    entered = entered_new;
                    members[a].remove(&u);
                    members[b].insert(u);
                    labels[u] = b;
                    moved = true;
                }
                for &b in &touched {
                    mark[b] = false;
                    w_to[b] = 0.0;
                }
                touched.clear();
            }

            if !moved {
                return labels;
            }
            let next = canonical(&labels);
            let value = self.objective(&next);
            if value < best {
                best = value;
                labels = next;
            } else {
                return start;
            }
        }
    }

    /// Local moves, then aggregation of the parts into units and local moves again, until a
    /// level merges nothing.
    fn multilevel(&self, labels: Vec<usize>) -> Vec<usize> {
        let mut to_unit: Vec<usize> = (0..self.len()).collect();
        let mut level = self.clone();
        let mut level_labels = labels;
        loop {
            level_labels = level.local_moves(level_labels);
            let parts = parts_of(&level_labels).len();
            if parts == level.len() {
                break;
            }
            let (next, map) = level.aggregate(&level_labels);
            for unit in &mut to_unit {
                *unit = map[*unit];
            }
            level_labels = (0..next.len()).collect();
            level = next;
        }
        canonical(
            &to_unit
                .iter()
                .map(|&unit| level_labels[unit])
                .collect::<Vec<_>>(),
        )
    }

    /// Parts of the best labelling found from singletons, each ascending, parts ordered by
    /// smallest member. Repeats multilevel from its own result while that strictly helps, which
    /// lets single units leave the modules an aggregation froze them into.
    pub(crate) fn optimize(&self) -> Vec<Vec<usize>> {
        let mut labels: Vec<usize> = (0..self.len()).collect();
        let mut best = self.objective(&labels);
        loop {
            let next = self.multilevel(labels.clone());
            let value = self.objective(&next);
            if value < best {
                best = value;
                labels = next;
            } else {
                return parts_of(&labels);
            }
        }
    }
}

/// Relabels each part by its smallest member, so equal partitions get equal labels.
fn canonical(labels: &[usize]) -> Vec<usize> {
    let mut first = vec![usize::MAX; labels.len()];
    labels
        .iter()
        .enumerate()
        .map(|(u, &l)| {
            if first[l] == usize::MAX {
                first[l] = u;
            }
            first[l]
        })
        .collect()
}

/// Parts of a canonical labelling, ascending by label, members ascending.
fn parts_of(labels: &[usize]) -> Vec<Vec<usize>> {
    let mut parts: Vec<Vec<usize>> = vec![Vec::new(); labels.len()];
    for (u, &l) in labels.iter().enumerate() {
        parts[l].push(u);
    }
    parts.retain(|p| !p.is_empty());
    parts
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::Weight;

    /// Six blocks of four nodes. Pair `i < j` is an edge when `h = (3i + 4j + ij) mod 97` is
    /// below 75 inside a block or below 6 across blocks. Written by rule, no generator.
    fn noisy_blocks() -> Graph<u32> {
        let w = Weight::new(1.0).expect("valid");
        let mut edges = Vec::new();
        for i in 0..24u32 {
            for j in i + 1..24 {
                let h = (3 * i + 4 * j + i * j) % 97;
                let limit = if i / 4 == j / 4 { 75 } else { 6 };
                if h < limit {
                    edges.push((i, j, w));
                }
            }
        }
        Graph::build((0..24).collect(), edges).expect("valid")
    }

    fn labels_of(parts: &[Vec<usize>], n: usize) -> Vec<usize> {
        let mut labels = vec![0; n];
        for part in parts {
            for &u in part {
                labels[u] = part[0];
            }
        }
        labels
    }

    #[test]
    fn optimize_repeats_until_no_single_move_helps() {
        let g = noisy_blocks();
        let all: Vec<usize> = (0..g.len()).collect();
        let net = Net::of_nodes(&g, &all, 0.0);

        // Precondition: one multilevel pass leaves a unit that a single move would improve, so
        // only the repeat can reach a partition with no such unit.
        let once = net.multilevel(all.clone());
        assert_ne!(net.local_moves(once.clone()), once);

        let best = labels_of(&net.optimize(), net.len());
        assert!(
            net.objective(&best) < net.objective(&once),
            "{} vs {}",
            net.objective(&best),
            net.objective(&once)
        );
        assert_eq!(net.local_moves(best.clone()), best);
    }
}
