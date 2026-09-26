use crate::codelength::{children_cost, exit_flow, leaf_cost};
use crate::optimize::Net;
use crate::tree::Node;
use crate::two_level::{flat, partition, whole};
use crate::{Graph, ModuleTree, TreeError};

/// The best multi-level partition found under the hierarchical map equation.
///
/// Starts from the flat search, then at every module tries two changes, each kept only when it
/// makes that module's part of the description strictly shorter:
///
/// - **Coarsen**: group the module's children into new intermediate modules, found by the same
///   optimizer run over the children as units. Repeated while it helps. Grouping everything into
///   one module, or leaving every child alone, describes the same walk at equal or greater
///   length, so those two are never proposed.
/// - **Refine**: split each leaf into submodules found by the optimizer over its own nodes, then
///   treat those submodules the same way.
///
/// Depth is found from the data, not declared. Refining stops because every accepted split
/// yields strictly smaller modules and one node cannot split; coarsening stops because every
/// accepted grouping strictly reduces the number of children. The hierarchy is not seeded from
/// any caller-supplied structure.
///
/// ```
/// use mapeq::{codelength, hierarchical, Graph, Weight};
///
/// let w = Weight::new(1.0).expect("finite");
/// let edges = vec![(1, 2, w), (2, 3, w), (1, 3, w), (4, 5, w), (5, 6, w), (4, 6, w), (3, 4, w)];
/// let g = Graph::build(vec![1, 2, 3, 4, 5, 6], edges).expect("valid");
/// let tree = hierarchical(&g).expect("graph has flow");
/// assert!(codelength(&g, &tree).expect("scored").is_finite());
/// ```
pub fn hierarchical<K: Ord + Clone>(graph: &Graph<K>) -> Result<ModuleTree<K>, TreeError<K>> {
    let all = whole(graph)?;
    let top = flat(graph, all);
    let top = coarsen(graph, 0.0, top);
    let top = top.into_iter().map(|c| descend(graph, c)).collect();
    Ok(ModuleTree::from_index(graph, top))
}

/// Adds intermediate levels above `children` while that strictly shortens the module whose
/// exit flow is `exit`.
fn coarsen<K>(graph: &Graph<K>, exit: f64, mut children: Vec<Node>) -> Vec<Node> {
    loop {
        if children.len() < 3 {
            return children;
        }
        let groups = Net::of_modules(graph, &children, exit).optimize();
        if groups.len() <= 1 || groups.len() >= children.len() {
            return children;
        }
        let candidate = group(&children, &groups);
        if children_cost(graph, exit, &candidate) < children_cost(graph, exit, &children) {
            children = candidate;
        } else {
            return children;
        }
    }
}

/// `children` regrouped as `groups`. A group of one stays that child: a module wrapping a single
/// child describes the same walk at `2q` more bits, `q` its exit flow, and adds a level that
/// holds nothing new.
fn group(children: &[Node], groups: &[Vec<usize>]) -> Vec<Node> {
    groups
        .iter()
        .map(|g| match g.as_slice() {
            [only] => children[*only].clone(),
            _ => Node::Internal(g.iter().map(|&c| children[c].clone()).collect()),
        })
        .collect()
}

/// Replaces each leaf below `node` by its refinement when that is strictly shorter.
fn descend<K>(graph: &Graph<K>, node: Node) -> Node {
    match node {
        Node::Internal(children) => {
            Node::Internal(children.into_iter().map(|c| descend(graph, c)).collect())
        }
        Node::Leaf(members) => {
            let exit = exit_flow(graph, &members);
            let as_leaf = leaf_cost(graph, &members, exit);
            match partition(graph, &members, exit) {
                Some(parts) if children_cost(graph, exit, &parts) < as_leaf => {
                    let parts = coarsen(graph, exit, parts);
                    Node::Internal(parts.into_iter().map(|c| descend(graph, c)).collect())
                }
                _ => Node::Leaf(members),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Module, Weight, codelength, two_level};

    /// Two groups of three 5-cliques. Inside a group, each pair of cliques shares `inner`
    /// unit edges; the two groups share one unit edge.
    fn nested(inner: u32) -> Graph<u32> {
        let mut edges = Vec::new();
        let w = Weight::new(1.0).expect("valid");
        for c in 0..6u32 {
            for a in 0..5 {
                for b in a + 1..5 {
                    edges.push((c * 5 + a, c * 5 + b, w));
                }
            }
        }
        for group in 0..2u32 {
            for x in 0..3u32 {
                for y in x + 1..3 {
                    let (cx, cy) = (group * 3 + x, group * 3 + y);
                    for k in 0..inner {
                        edges.push((cx * 5 + k, cy * 5 + (4 - k), w));
                    }
                }
            }
        }
        edges.push((0, 29, w));
        Graph::build((0..30).collect(), edges).expect("valid")
    }

    fn expected(g: &Graph<u32>) -> ModuleTree<u32> {
        let clique = |c: u32| Module::Leaf((c * 5..c * 5 + 5).collect());
        ModuleTree::new(
            g,
            vec![
                Module::Internal((0..3).map(clique).collect()),
                Module::Internal((3..6).map(clique).collect()),
            ],
        )
        .expect("valid")
    }

    /// Eight modules in a ring, joined by unit edges. Module `m` is two 5-cliques, nodes
    /// `10m..10m+5` and `10m+5..10m+10`, joined by two edges of weight `join`.
    fn pairs(join: f64) -> Graph<u32> {
        let w = |x: f64| Weight::new(x).expect("valid");
        let mut edges = Vec::new();
        for c in 0..16u32 {
            for a in 0..5 {
                for b in a + 1..5 {
                    edges.push((c * 5 + a, c * 5 + b, w(1.0)));
                }
            }
        }
        for m in 0..8u32 {
            let base = m * 10;
            edges.push((base, base + 9, w(join)));
            edges.push((base + 5, base + 4, w(join)));
            edges.push((base + 1, (base + 12) % 80, w(1.0)));
        }
        Graph::build((0..80).collect(), edges).expect("valid")
    }

    #[test]
    fn hierarchy_rejects_a_coarsening_that_is_not_shorter() {
        // Eight 5-cliques in a ring, clique `c` joined to clique `c+1` by one unit edge.
        let w = Weight::new(1.0).expect("valid");
        let mut edges = Vec::new();
        for c in 0..8u32 {
            for a in 0..5 {
                for b in a + 1..5 {
                    edges.push((c * 5 + a, c * 5 + b, w));
                }
            }
            edges.push((c * 5, ((c + 1) % 8) * 5 + 1, w));
        }
        let g = Graph::build((0..40).collect(), edges).expect("valid");
        let cliques = ModuleTree::new(
            &g,
            (0..8u32)
                .map(|c| Module::Leaf((c * 5..c * 5 + 5).collect()))
                .collect(),
        )
        .expect("valid");
        let flat = two_level(&g).expect("has flow");
        assert_eq!(flat, cliques);

        // Precondition: the search over the cliques proposes a real grouping, and it is not
        // shorter. So only the acceptance comparison keeps it out.
        let children = flat.to_index(&g).expect("valid");
        let groups = Net::of_modules(&g, &children, 0.0).optimize();
        assert!(
            groups.len() > 1 && groups.len() < children.len(),
            "{groups:?}"
        );
        let candidate = group(&children, &groups);
        assert!(children_cost(&g, 0.0, &candidate) >= children_cost(&g, 0.0, &children));

        assert_eq!(hierarchical(&g).expect("has flow"), flat);
    }

    fn ten_node_modules(g: &Graph<u32>) -> ModuleTree<u32> {
        let module = |m: u32| Module::Leaf((m * 10..m * 10 + 10).collect());
        ModuleTree::new(g, (0..8).map(module).collect()).expect("valid")
    }

    #[test]
    fn hierarchy_rejects_a_refinement_that_is_not_shorter() {
        let g = pairs(8.0);
        let flat = two_level(&g).expect("has flow");
        assert_eq!(flat, ten_node_modules(&g));

        // Precondition: the search inside a module does propose a split, and it is not shorter
        // than the module left whole. So only the acceptance comparison keeps it out.
        let members: Vec<usize> = (0..10).collect();
        let exit = exit_flow(&g, &members);
        let parts = partition(&g, &members, exit).expect("a split is proposed");
        assert!(children_cost(&g, exit, &parts) >= leaf_cost(&g, &members, exit));

        assert_eq!(hierarchical(&g).expect("has flow"), flat);
    }

    #[test]
    fn hierarchy_refines_modules_with_inner_structure() {
        let g = pairs(2.0);
        let halves = |m: u32| {
            Module::Internal(vec![
                Module::Leaf((m * 10..m * 10 + 5).collect()),
                Module::Leaf((m * 10 + 5..m * 10 + 10).collect()),
            ])
        };
        let flat_want = ten_node_modules(&g);
        let want = ModuleTree::new(&g, (0..8).map(halves).collect()).expect("valid");

        // Precondition: the flat search stops at the ten-node modules, so the halves can only
        // come from refining a leaf.
        let flat = two_level(&g).expect("has flow");
        assert_eq!(flat, flat_want);

        let got = hierarchical(&g).expect("has flow");
        assert_eq!(got, want);
        assert!(codelength(&g, &got).expect("scored") < codelength(&g, &flat).expect("scored"));
    }

    #[test]
    fn hierarchy_rejects_a_coarsening_of_equal_length() {
        // Two 5-cliques joined by one edge, plus an edgeless node.
        let w = Weight::new(1.0).expect("valid");
        let mut edges = Vec::new();
        for c in 0..2u32 {
            for a in 0..5 {
                for b in a + 1..5 {
                    edges.push((c * 5 + a, c * 5 + b, w));
                }
            }
        }
        edges.push((4, 5, w));
        let g = Graph::build((0..11).collect(), edges).expect("valid");
        let flat = two_level(&g).expect("has flow");
        let want = ModuleTree::new(
            &g,
            vec![
                Module::Leaf((0..5).collect()),
                Module::Leaf((5..10).collect()),
                Module::Leaf(vec![10]),
            ],
        )
        .expect("valid");
        assert_eq!(flat, want);

        // Precondition: the search groups the two cliques, and since nothing else carries flow
        // that grouping costs exactly what the ungrouped children cost. So only strictness in
        // the acceptance comparison keeps it out.
        let children = flat.to_index(&g).expect("valid");
        let groups = Net::of_modules(&g, &children, 0.0).optimize();
        assert_eq!(groups, vec![vec![0, 1], vec![2]]);
        let candidate = group(&children, &groups);
        assert_eq!(
            children_cost(&g, 0.0, &candidate).to_bits(),
            children_cost(&g, 0.0, &children).to_bits()
        );

        assert_eq!(hierarchical(&g).expect("has flow"), flat);
    }

    fn lone_children<K: Ord + Clone>(module: &Module<K>) -> usize {
        match module {
            Module::Leaf(_) => 0,
            Module::Internal(children) => {
                usize::from(children.len() == 1) + children.iter().map(lone_children).sum::<usize>()
            }
        }
    }

    #[test]
    fn hierarchy_never_wraps_a_lone_child() {
        // `nested(1)`, a seventh 5-clique bridged to node 0, and an edgeless node 35.
        let w = Weight::new(1.0).expect("valid");
        let mut edges: Vec<(u32, u32, Weight)> = nested(1)
            .edges()
            .into_iter()
            .map(|(a, b, x)| (a, b, Weight::new(x).expect("valid")))
            .collect();
        for a in 30..35u32 {
            for b in a + 1..35 {
                edges.push((a, b, w));
            }
        }
        edges.push((0, 30, w));
        let g = Graph::build((0..36).collect(), edges).expect("valid");

        let flat = two_level(&g).expect("has flow");
        assert_eq!(flat.children().len(), 8, "{flat:?}");

        let got = hierarchical(&g).expect("has flow");
        // Precondition: coarsening ran, so a group of one was proposed and had to be kept bare.
        assert!(
            got.children()
                .iter()
                .any(|m| matches!(m, Module::Internal(_))),
            "{got:?}"
        );
        assert!(got.children().contains(&Module::Leaf(vec![35])), "{got:?}");
        assert_eq!(got.children().iter().map(lone_children).sum::<usize>(), 0);
        assert!(codelength(&g, &got).expect("scored") < codelength(&g, &flat).expect("scored"));
    }

    #[test]
    fn hierarchy_selects_strictly_better_nested_tree() {
        for inner in [1, 2] {
            let g = nested(inner);
            let got = hierarchical(&g).expect("has flow");
            let want = expected(&g);
            assert_eq!(got, want, "inner links {inner}");
            let flat = two_level(&g).expect("has flow");
            assert!(
                codelength(&g, &got).expect("scored") < codelength(&g, &flat).expect("scored"),
                "inner links {inner}"
            );
        }
    }
}
