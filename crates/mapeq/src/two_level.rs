use crate::codelength::children_cost;
use crate::optimize::Net;
use crate::tree::Node;
use crate::{Graph, ModuleTree, TreeError};

/// The best flat partition found: one level of modules under the root.
///
/// Local moves plus aggregation from the singleton partition, with the whole graph as one module
/// kept whenever no partition found is strictly shorter.
///
/// ```
/// use mapeq::{codelength, two_level, Graph, ModuleTree, Weight};
///
/// let w = Weight::new(1.0).expect("finite");
/// let edges = vec![(1, 2, w), (2, 3, w), (1, 3, w), (4, 5, w), (5, 6, w), (4, 6, w), (3, 4, w)];
/// let g = Graph::build(vec![1, 2, 3, 4, 5, 6], edges).expect("valid");
/// let tree = two_level(&g).expect("graph has flow");
/// assert_eq!(tree.children().len(), 2);
/// let one = ModuleTree::one_module(&g).expect("valid");
/// assert!(codelength(&g, &tree).expect("scored") < codelength(&g, &one).expect("scored"));
/// ```
pub fn two_level<K: Ord + Clone>(graph: &Graph<K>) -> Result<ModuleTree<K>, TreeError<K>> {
    let all = whole(graph)?;
    Ok(ModuleTree::from_index(graph, flat(graph, all)))
}

pub(crate) fn whole<K: Ord + Clone>(graph: &Graph<K>) -> Result<Vec<usize>, TreeError<K>> {
    if graph.total() <= 0.0 {
        return Err(TreeError::NoFlow);
    }
    Ok((0..graph.len()).collect())
}

/// Root children for the flat search over every node.
pub(crate) fn flat<K>(graph: &Graph<K>, all: Vec<usize>) -> Vec<Node> {
    let one = vec![Node::Leaf(all.clone())];
    match partition(graph, &all, 0.0) {
        Some(parts) if children_cost(graph, 0.0, &parts) < children_cost(graph, 0.0, &one) => parts,
        _ => one,
    }
}

/// Two or more leaf parts of `members` found by the optimizer, or `None`.
pub(crate) fn partition<K>(graph: &Graph<K>, members: &[usize], exit: f64) -> Option<Vec<Node>> {
    if members.len() < 2 {
        return None;
    }
    let parts = Net::of_nodes(graph, members, exit).optimize();
    (parts.len() >= 2).then(|| {
        parts
            .into_iter()
            .map(|p| Node::Leaf(p.into_iter().map(|u| members[u]).collect()))
            .collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Module, Weight, codelength};

    fn graph(nodes: &[u32], edges: &[(u32, u32, f64)]) -> Graph<u32> {
        Graph::build(
            nodes.to_vec(),
            edges
                .iter()
                .map(|&(a, b, x)| (a, b, Weight::new(x).expect("valid"))),
        )
        .expect("valid")
    }

    #[test]
    fn two_level_keeps_one_module_when_nothing_is_shorter() {
        let mut edges = Vec::new();
        for a in 1..=5 {
            for b in a + 1..=5 {
                edges.push((a, b, 1.0));
            }
        }
        let g = graph(&[1, 2, 3, 4, 5], &edges);
        let got = two_level(&g).expect("has flow");
        assert_eq!(got, ModuleTree::one_module(&g).expect("valid"));
    }

    #[test]
    fn two_level_keeps_one_module_on_a_tie() {
        // A triangle plus an edgeless node. The node has visit rate 0, so setting it apart
        // costs exactly what keeping it in costs.
        let g = graph(&[1, 2, 3, 4], &[(1, 2, 1.0), (2, 3, 1.0), (1, 3, 1.0)]);
        let one = ModuleTree::one_module(&g).expect("valid");
        let apart = ModuleTree::new(&g, vec![Module::Leaf(vec![1, 2, 3]), Module::Leaf(vec![4])])
            .expect("valid");
        assert_eq!(
            codelength(&g, &apart).expect("scored").to_bits(),
            codelength(&g, &one).expect("scored").to_bits()
        );
        // Precondition: the search proposes exactly that tie.
        let all: Vec<usize> = (0..4).collect();
        assert_eq!(
            partition(&g, &all, 0.0),
            Some(vec![Node::Leaf(vec![0, 1, 2]), Node::Leaf(vec![3])])
        );

        assert_eq!(two_level(&g).expect("has flow"), one);
    }

    #[test]
    fn two_level_finds_the_ring_of_cliques() {
        // Four 4-cliques joined in a ring by single edges.
        let mut edges = Vec::new();
        for c in 0..4u32 {
            let base = c * 4;
            for a in 0..4 {
                for b in a + 1..4 {
                    edges.push((base + a, base + b, 1.0));
                }
            }
            edges.push((base + 3, (base + 4) % 16, 1.0));
        }
        let nodes: Vec<u32> = (0..16).collect();
        let g = graph(&nodes, &edges);
        let got = two_level(&g).expect("has flow");
        let want = ModuleTree::new(
            &g,
            (0..4u32)
                .map(|c| Module::Leaf((c * 4..c * 4 + 4).collect()))
                .collect(),
        )
        .expect("valid");
        assert_eq!(got, want);
        let one = ModuleTree::one_module(&g).expect("valid");
        assert!(codelength(&g, &got).expect("scored") < codelength(&g, &one).expect("scored"));
    }
}
