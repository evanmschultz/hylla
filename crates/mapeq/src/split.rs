use crate::tree::Node;
use crate::{Graph, ModuleTree, TreeError};

/// Splits every module whose members are not connected into one module per connected
/// component, bottom-up, over positive-weight edges.
///
/// Children are split before their parent, so each child already lies inside one component of
/// its parent and a parent's parts are formed from whole children. The root is never replaced:
/// it is not a community, so a disconnected graph shows as separate top-level modules. No level
/// is added. A part of a split module that holds one child becomes that child: a module
/// wrapping a single child describes the same walk at `2q` more bits, `q` its exit flow. A
/// connected module is left exactly as given.
///
/// This restores connectedness only. It does not make the result locally optimal in the sense
/// Leiden proves for its own randomized refinement, and no such claim is made.
///
/// ```
/// use mapeq::{split_disconnected, Graph, Module, ModuleTree, Weight};
///
/// let w = Weight::new(1.0).expect("finite");
/// let g = Graph::build(vec![1, 2, 3, 4], vec![(1, 2, w), (3, 4, w)]).expect("valid");
/// let one = ModuleTree::one_module(&g).expect("valid");
/// let split = split_disconnected(&g, &one).expect("valid");
/// assert_eq!(split.children(), &[Module::Leaf(vec![1, 2]), Module::Leaf(vec![3, 4])]);
/// ```
pub fn split_disconnected<K: Ord + Clone>(
    graph: &Graph<K>,
    tree: &ModuleTree<K>,
) -> Result<ModuleTree<K>, TreeError<K>> {
    let children = tree
        .to_index(graph)?
        .into_iter()
        .flat_map(|c| split_node(graph, c))
        .collect();
    Ok(ModuleTree::from_index(graph, children))
}

fn split_node<K>(graph: &Graph<K>, node: Node) -> Vec<Node> {
    match node {
        Node::Leaf(mut members) => {
            members.sort_unstable();
            components(graph, &members)
                .into_iter()
                .map(Node::Leaf)
                .collect()
        }
        Node::Internal(children) => {
            let children: Vec<Node> = children
                .into_iter()
                .flat_map(|c| split_node(graph, c))
                .collect();
            let members = Node::Internal(children.clone()).members();
            let parts = components(graph, &members);
            if parts.len() == 1 {
                return vec![Node::Internal(children)];
            }
            let mut owner: Vec<(usize, usize)> = parts
                .iter()
                .enumerate()
                .flat_map(|(c, m)| m.iter().map(move |&i| (i, c)))
                .collect();
            owner.sort_unstable();
            let mut grouped: Vec<Vec<Node>> = vec![Vec::new(); parts.len()];
            for child in children {
                let first = child.members()[0];
                let pos = owner
                    .binary_search_by_key(&first, |&(n, _)| n)
                    .unwrap_or_else(|_| unreachable!("every member has a component"));
                grouped[owner[pos].1].push(child);
            }
            grouped
                .into_iter()
                .map(|part| match <[Node; 1]>::try_from(part) {
                    Ok([only]) => only,
                    Err(part) => Node::Internal(part),
                })
                .collect()
        }
    }
}

/// Connected components of the subgraph `members` (ascending) induces, each ascending, ordered
/// by smallest member.
fn components<K>(graph: &Graph<K>, members: &[usize]) -> Vec<Vec<usize>> {
    let mut seen = vec![false; members.len()];
    let mut out = Vec::new();
    for start in 0..members.len() {
        if seen[start] {
            continue;
        }
        seen[start] = true;
        let mut stack = vec![start];
        let mut part = Vec::new();
        while let Some(pos) = stack.pop() {
            part.push(members[pos]);
            for &(j, _) in graph.neighbours(members[pos]) {
                if let Ok(next) = members.binary_search(&j)
                    && !seen[next]
                {
                    seen[next] = true;
                    stack.push(next);
                }
            }
        }
        part.sort_unstable();
        out.push(part);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Module, Weight};

    #[test]
    fn split_yields_connected_components_of_each_module() {
        let w = |x: f64| Weight::new(x).expect("valid");
        let edges = vec![
            (0, 2, w(1.0)),
            (2, 6, w(1.0)),
            (4, 6, w(1.0)),
            (0, 1, w(1.0)),
            (1, 3, w(1.0)),
            (4, 5, w(1.0)),
            (5, 7, w(1.0)),
            (0, 4, w(0.0)),
        ];
        let g = Graph::build((0..8u32).collect(), edges).expect("valid");
        use Module::{Internal, Leaf};
        let input = ModuleTree::new(
            &g,
            vec![
                Internal(vec![Leaf(vec![0, 4]), Leaf(vec![2, 6])]),
                Internal(vec![Leaf(vec![1, 5, 7]), Leaf(vec![3])]),
            ],
        )
        .expect("valid");
        let want = ModuleTree::new(
            &g,
            vec![
                Internal(vec![Leaf(vec![0]), Leaf(vec![2, 6]), Leaf(vec![4])]),
                Internal(vec![Leaf(vec![1]), Leaf(vec![3])]),
                Leaf(vec![5, 7]),
            ],
        )
        .expect("valid");
        assert_eq!(split_disconnected(&g, &input).expect("valid"), want);
    }
}
