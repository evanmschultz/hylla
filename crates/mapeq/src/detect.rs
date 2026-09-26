use crate::{Graph, ModuleTree, TreeError, hierarchical, split_disconnected};

/// Community detection: [`hierarchical`] followed by [`split_disconnected`].
///
/// A graph with zero total edge weight is refused with [`TreeError::NoFlow`]; one with some
/// weight and some edgeless nodes returns each edgeless node as its own module.
///
/// ```
/// use mapeq::{detect, Graph, Module, Weight};
///
/// let w = Weight::new(1.0).expect("finite");
/// let edges = vec![(1, 2, w), (2, 3, w), (1, 3, w), (4, 5, w), (5, 6, w), (4, 6, w)];
/// let g = Graph::build(vec![1, 2, 3, 4, 5, 6, 7], edges).expect("valid");
/// let tree = detect(&g).expect("graph has flow");
/// assert_eq!(
///     tree.children(),
///     &[Module::Leaf(vec![1, 2, 3]), Module::Leaf(vec![4, 5, 6]), Module::Leaf(vec![7])]
/// );
/// ```
pub fn detect<K: Ord + Clone>(graph: &Graph<K>) -> Result<ModuleTree<K>, TreeError<K>> {
    split_disconnected(graph, &hierarchical(graph)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Module, Weight};

    #[test]
    fn detect_splits_what_the_search_leaves_whole() {
        // A triangle plus an edgeless node: setting the node apart is a tie, so the search keeps
        // one module and only the split pass separates them.
        let w = Weight::new(1.0).expect("valid");
        let g =
            Graph::build(vec![1, 2, 3, 4], vec![(1, 2, w), (2, 3, w), (1, 3, w)]).expect("valid");
        assert_eq!(
            hierarchical(&g).expect("has flow"),
            ModuleTree::one_module(&g).expect("valid")
        );
        assert_eq!(
            detect(&g).expect("has flow").children(),
            &[Module::Leaf(vec![1, 2, 3]), Module::Leaf(vec![4])]
        );
    }
}
