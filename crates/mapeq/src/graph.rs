use std::fmt;

use crate::Weight;

/// An undirected weighted graph over caller-chosen keys.
///
/// Direction is unrepresentable: each unordered pair is stored once under its (smaller, larger)
/// key order, so every algorithm in the crate sees undirected flow. Every order the crate walks is
/// derived from `K: Ord`, never from insertion order, which is what makes results independent of
/// how the caller enumerated its input.
///
/// ```
/// use mapeq::{Graph, Weight};
///
/// let w = Weight::new(1.0).expect("finite");
/// let g = Graph::build(vec!["a", "b", "c"], vec![("a", "b", w), ("c", "b", w)])
///     .expect("consistent graph");
/// assert_eq!(g.nodes(), &["a", "b", "c"]);
/// assert_eq!(g.strengths(), &[1.0, 2.0, 1.0]);
/// ```
#[derive(Debug, Clone)]
pub struct Graph<K> {
    nodes: Vec<K>,
    pairs: Vec<(usize, usize, f64)>,
    adjacency: Vec<Vec<(usize, f64)>>,
    strengths: Vec<f64>,
    total: f64,
}

impl<K: Ord + Clone> Graph<K> {
    /// Builds the graph from an authoritative node list and an edge list.
    ///
    /// The node list is the only source of membership: an edge may not introduce a node, so a
    /// node with no edge is still a member. Parallel entries are summed in ascending weight order
    /// so the sum does not depend on input order. A zero weight leaves the pair out of the
    /// adjacency while its endpoints stay members. A self entry is refused: the papers state no
    /// flow convention for it, and choosing one here would be inventing one.
    pub fn build(
        nodes: Vec<K>,
        edges: impl IntoIterator<Item = (K, K, Weight)>,
    ) -> Result<Self, GraphError<K>> {
        let mut nodes = nodes;
        nodes.sort();
        if let Some(pair) = nodes.windows(2).find(|w| w[0] == w[1]) {
            return Err(GraphError::DuplicateNode {
                key: pair[0].clone(),
            });
        }

        let mut entries = Vec::new();
        for (a, b, w) in edges {
            let ia = nodes
                .binary_search(&a)
                .map_err(|_| GraphError::UnknownEndpoint { key: a.clone() })?;
            let ib = nodes
                .binary_search(&b)
                .map_err(|_| GraphError::UnknownEndpoint { key: b.clone() })?;
            if ia == ib {
                return Err(GraphError::SelfLink { key: a });
            }
            if w.get() > 0.0 {
                entries.push((ia.min(ib), ia.max(ib), w.get()));
            }
        }
        entries.sort_by(|x, y| (x.0, x.1).cmp(&(y.0, y.1)).then(x.2.total_cmp(&y.2)));

        let mut pairs: Vec<(usize, usize, f64)> = Vec::new();
        for (i, j, w) in entries {
            match pairs.last_mut() {
                Some(last) if last.0 == i && last.1 == j => last.2 += w,
                _ => pairs.push((i, j, w)),
            }
        }
        if let Some(&(i, j, _)) = pairs.iter().find(|p| !p.2.is_finite()) {
            return Err(GraphError::NonFinitePairSum {
                a: nodes[i].clone(),
                b: nodes[j].clone(),
            });
        }

        let mut adjacency = vec![Vec::new(); nodes.len()];
        let mut strengths = vec![0.0f64; nodes.len()];
        for &(i, j, w) in &pairs {
            adjacency[i].push((j, w));
            adjacency[j].push((i, w));
            strengths[i] += w;
            strengths[j] += w;
        }
        if let Some(i) = strengths.iter().position(|s| !s.is_finite()) {
            return Err(GraphError::NonFiniteStrength {
                key: nodes[i].clone(),
            });
        }
        let total: f64 = strengths.iter().sum();
        if !total.is_finite() {
            return Err(GraphError::NonFiniteTotal);
        }

        Ok(Self {
            nodes,
            pairs,
            adjacency,
            strengths,
            total,
        })
    }

    /// Members, ascending by key.
    pub fn nodes(&self) -> &[K] {
        &self.nodes
    }

    /// Stored pairs, ascending by (smaller key, larger key), each with its summed weight.
    pub fn edges(&self) -> Vec<(K, K, f64)> {
        self.pairs
            .iter()
            .map(|&(i, j, w)| (self.nodes[i].clone(), self.nodes[j].clone(), w))
            .collect()
    }

    /// Weighted degree of each member, in [`nodes`](Self::nodes) order.
    pub fn strengths(&self) -> &[f64] {
        &self.strengths
    }

    /// Sum of all strengths, twice the total edge weight. Visit rates are strength over this.
    pub fn total_strength(&self) -> f64 {
        self.total
    }

    pub(crate) fn index_of(&self, key: &K) -> Option<usize> {
        self.nodes.binary_search(key).ok()
    }
}

impl<K> Graph<K> {
    pub(crate) fn len(&self) -> usize {
        self.nodes.len()
    }

    pub(crate) fn key(&self, i: usize) -> &K {
        &self.nodes[i]
    }

    /// Neighbours of node `i`, ascending by index, positive weights only.
    pub(crate) fn neighbours(&self, i: usize) -> &[(usize, f64)] {
        &self.adjacency[i]
    }

    pub(crate) fn strength(&self, i: usize) -> f64 {
        self.strengths[i]
    }

    pub(crate) fn total(&self) -> f64 {
        self.total
    }
}

/// Why [`Graph::build`] refused its input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GraphError<K> {
    DuplicateNode { key: K },
    UnknownEndpoint { key: K },
    SelfLink { key: K },
    NonFinitePairSum { a: K, b: K },
    NonFiniteStrength { key: K },
    NonFiniteTotal,
}

impl<K: fmt::Debug> fmt::Display for GraphError<K> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateNode { key } => write!(f, "node {key:?} is listed twice"),
            Self::UnknownEndpoint { key } => {
                write!(f, "edge endpoint {key:?} is not in the node list")
            }
            Self::SelfLink { key } => write!(
                f,
                "edge from {key:?} to itself: no flow convention is defined for a self link"
            ),
            Self::NonFinitePairSum { a, b } => {
                write!(f, "summed weight between {a:?} and {b:?} is not finite")
            }
            Self::NonFiniteStrength { key } => {
                write!(f, "weighted degree of {key:?} is not finite")
            }
            Self::NonFiniteTotal => write!(f, "total edge weight is not finite"),
        }
    }
}

impl<K: fmt::Debug> std::error::Error for GraphError<K> {}

#[cfg(test)]
mod tests {
    use super::*;

    fn w(x: f64) -> Weight {
        Weight::new(x).expect("test weight is valid")
    }

    type View = (Vec<u32>, Vec<(u32, u32, u64)>, Vec<u64>);

    fn view(g: &Graph<u32>) -> View {
        (
            g.nodes().to_vec(),
            g.edges()
                .into_iter()
                .map(|(a, b, x)| (a, b, x.to_bits()))
                .collect(),
            g.strengths().iter().map(|x| x.to_bits()).collect(),
        )
    }

    #[test]
    fn graph_canonical_under_reversal_permutation_and_split_duplicates() {
        // Descending node list and a max-key-first edge, so neither order can pass by accident.
        let nodes = vec![7, 6, 5, 4, 3, 2, 1];
        let base = vec![
            (2, 1, w(3.0)),
            (3, 2, w(1.5)),
            (1, 3, w((0.1f64 + 0.2) + 0.3)),
            (4, 5, w(0.1)),
            (4, 6, w(0.2)),
            (4, 1, w(0.3)),
            (5, 6, w(0.0)),
            (6, 7, w(-0.0)),
        ];
        let mut rewrites: Vec<Vec<(u32, u32, Weight)>> = Vec::new();
        rewrites.push(base.clone());
        rewrites.push(base.iter().map(|&(a, b, x)| (b, a, x)).collect());
        rewrites.push(base.iter().rev().copied().collect());
        let mut split3 = base.clone();
        split3[0] = (2, 1, w(1.0));
        split3.push((1, 2, w(2.0)));
        rewrites.push(split3);
        let mut parts = base.clone();
        parts[2] = (1, 3, w(0.1));
        parts.push((3, 1, w(0.2)));
        parts.push((1, 3, w(0.3)));
        rewrites.push(parts.clone());
        let mut parts_rev = base.clone();
        parts_rev[2] = (1, 3, w(0.3));
        parts_rev.push((3, 1, w(0.2)));
        parts_rev.push((1, 3, w(0.1)));
        rewrites.push(parts_rev);

        let e13 = (0.1f64 + 0.2) + 0.3;
        let expected: View = (
            vec![1, 2, 3, 4, 5, 6, 7],
            vec![
                (1, 2, 3.0f64.to_bits()),
                (1, 3, e13.to_bits()),
                (1, 4, 0.3f64.to_bits()),
                (2, 3, 1.5f64.to_bits()),
                (4, 5, 0.1f64.to_bits()),
                (4, 6, 0.2f64.to_bits()),
            ],
            vec![
                ((3.0 + e13) + 0.3f64).to_bits(),
                (3.0 + 1.5f64).to_bits(),
                (e13 + 1.5).to_bits(),
                ((0.3f64 + 0.1) + 0.2).to_bits(),
                0.1f64.to_bits(),
                0.2f64.to_bits(),
                0.0f64.to_bits(),
            ],
        );
        for (n, edges) in rewrites.into_iter().enumerate() {
            let g = Graph::build(nodes.clone(), edges).expect("fixture is consistent");
            assert_eq!(view(&g), expected, "rewrite {n}");
        }
    }

    #[test]
    fn graph_refuses_a_non_finite_pair_sum() {
        let big = w(f64::MAX);
        assert!(matches!(
            Graph::build(vec![1, 2], vec![(1, 2, big), (2, 1, big)]),
            Err(GraphError::NonFinitePairSum { a: 1, b: 2 })
        ));
    }

    #[test]
    fn graph_refuses_a_non_finite_strength() {
        let big = w(f64::MAX);
        assert!(matches!(
            Graph::build(vec![1, 2, 3], vec![(1, 2, big), (1, 3, big)]),
            Err(GraphError::NonFiniteStrength { key: 1 })
        ));
    }

    #[test]
    fn graph_refuses_a_self_link() {
        assert!(matches!(
            Graph::build(vec![1, 2], vec![(1, 1, w(5.0))]),
            Err(GraphError::SelfLink { key: 1 })
        ));
    }

    #[test]
    fn graph_refuses_an_inconsistent_node_list() {
        assert!(matches!(
            Graph::build(vec![1], vec![(1, 9, w(1.0))]),
            Err(GraphError::UnknownEndpoint { key: 9 })
        ));
        assert!(matches!(
            Graph::build(vec![1, 1], Vec::<(u32, u32, Weight)>::new()),
            Err(GraphError::DuplicateNode { key: 1 })
        ));
    }
}
