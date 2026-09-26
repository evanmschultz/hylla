use crate::tree::Node;
use crate::{Graph, ModuleTree, TreeError};

/// `x log2 x`, with the limit value 0 at 0. An empty codebook therefore costs nothing instead of
/// dividing zero by zero.
pub(crate) fn plogp(x: f64) -> f64 {
    if x > 0.0 { x * x.log2() } else { 0.0 }
}

/// Description length, in bits per step, of a random walk on `graph` coded by `tree`: the
/// hierarchical map equation under undirected flow.
///
/// Visit rates are closed form, strength over total strength, and the flow along an edge is its
/// weight over total strength in each direction. So there is no power iteration and nothing to
/// converge. Each module's codebook codes entry into each of its submodules (or visits to each
/// of its nodes, for a leaf) plus exit from the module itself; the root's codebook codes entry
/// into each top-level module and has no exit.
///
/// ```
/// use mapeq::{codelength, Graph, ModuleTree, Weight};
///
/// let w = Weight::new(1.0).expect("finite");
/// let g = Graph::build(vec![1, 2, 3], vec![(1, 2, w), (2, 3, w), (1, 3, w)]).expect("valid");
/// let one = ModuleTree::one_module(&g).expect("valid");
/// assert!((codelength(&g, &one).expect("scored") - 3f64.log2()).abs() < 1e-12);
/// let flat = ModuleTree::from_labels(&g, [(1, 'a'), (2, 'a'), (3, 'b')]).expect("valid");
/// assert!(codelength(&g, &flat).expect("scored") > codelength(&g, &one).expect("scored"));
/// ```
pub fn codelength<K: Ord + Clone>(
    graph: &Graph<K>,
    tree: &ModuleTree<K>,
) -> Result<f64, TreeError<K>> {
    Ok(children_cost(graph, 0.0, &tree.to_index(graph)?))
}

/// Visit rate of each member plus the members' summed visit rate.
fn visit_rates<K>(graph: &Graph<K>, members: &[usize]) -> (f64, f64) {
    let total = graph.total();
    let mut sum = 0.0;
    let mut entropy_part = 0.0;
    for &i in members {
        let p = graph.strength(i) / total;
        sum += p;
        entropy_part += plogp(p);
    }
    (sum, entropy_part)
}

/// Flow leaving a set of nodes, per step. `members` must be ascending.
pub(crate) fn exit_flow<K>(graph: &Graph<K>, members: &[usize]) -> f64 {
    let mut out = 0.0;
    for &i in members {
        for &(j, w) in graph.neighbours(i) {
            if members.binary_search(&j).is_err() {
                out += w;
            }
        }
    }
    out / graph.total()
}

/// Cost of a module with exit flow `exit` whose children are `children`: its own codebook plus
/// every codebook below it. The root is the case `exit == 0`.
pub(crate) fn children_cost<K>(graph: &Graph<K>, exit: f64, children: &[Node]) -> f64 {
    let exits: Vec<f64> = children
        .iter()
        .map(|c| exit_flow(graph, &c.members()))
        .collect();
    let entered: f64 = exits.iter().sum();
    let mut cost = plogp(exit + entered) - plogp(exit);
    for (child, &q) in children.iter().zip(&exits) {
        cost -= plogp(q);
        cost += node_cost(graph, child, q);
    }
    cost
}

/// Cost of one module, given its exit flow.
pub(crate) fn node_cost<K>(graph: &Graph<K>, node: &Node, exit: f64) -> f64 {
    match node {
        Node::Leaf(members) => leaf_cost(graph, members, exit),
        Node::Internal(children) => children_cost(graph, exit, children),
    }
}

pub(crate) fn leaf_cost<K>(graph: &Graph<K>, members: &[usize], exit: f64) -> f64 {
    let (visits, entropy_part) = visit_rates(graph, members);
    plogp(exit + visits) - plogp(exit) - entropy_part
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{Module, Weight};

    fn graph(nodes: &[u32], edges: &[(u32, u32, f64)]) -> Graph<u32> {
        Graph::build(
            nodes.to_vec(),
            edges
                .iter()
                .map(|&(a, b, x)| (a, b, Weight::new(x).expect("valid"))),
        )
        .expect("valid")
    }

    fn l(x: f64) -> f64 {
        if x > 0.0 { x * x.log2() } else { 0.0 }
    }

    fn check(got: f64, want: f64) {
        assert!(got.is_finite(), "{got}");
        assert!((got - want).abs() <= 1e-12, "got {got}, want {want}");
    }

    use Module::{Internal, Leaf};

    #[test]
    fn codelength_matches_hand_worked_values() {
        // (a) unit triangle, one module: log2 3.
        let tri = graph(&[1, 2, 3], &[(1, 2, 1.0), (2, 3, 1.0), (1, 3, 1.0)]);
        let t = ModuleTree::one_module(&tri).expect("valid");
        check(codelength(&tri, &t).expect("scored"), 3f64.log2());

        // (b) two disjoint unit triangles, one module each: log2 3 again, no exit flow anywhere.
        let two = graph(
            &[1, 2, 3, 4, 5, 6],
            &[
                (1, 2, 1.0),
                (2, 3, 1.0),
                (1, 3, 1.0),
                (4, 5, 1.0),
                (5, 6, 1.0),
                (4, 6, 1.0),
            ],
        );
        let t =
            ModuleTree::new(&two, vec![Leaf(vec![1, 2, 3]), Leaf(vec![4, 5, 6])]).expect("valid");
        check(codelength(&two, &t).expect("scored"), 3f64.log2());

        // (c) a-b 2, b-c 1, c-d 3, a-c 0.5 as {a,b} {c,d}. Total strength 13.
        // Strengths a 2.5, b 3, c 4.5, d 3. Crossing weight 1.5 each way per module.
        let c_edges = [(1, 2, 2.0), (2, 3, 1.0), (3, 4, 3.0), (1, 3, 0.5)];
        let gc = graph(&[1, 2, 3, 4], &c_edges);
        let tc = ModuleTree::new(&gc, vec![Leaf(vec![1, 2]), Leaf(vec![3, 4])]).expect("valid");
        let t = 13.0;
        let q = 1.5 / t;
        let nodes_c = l(2.5 / t) + l(3.0 / t) + l(4.5 / t) + l(3.0 / t);
        let want_c = l(2.0 * q) - 2.0 * (l(q) + l(q)) - nodes_c + l(q + 5.5 / t) + l(q + 7.5 / t);
        check(codelength(&gc, &tc).expect("scored"), want_c);

        // (e) (c) plus an isolated node as its own module: same value.
        let ge = graph(&[1, 2, 3, 4, 5], &c_edges);
        let te = ModuleTree::new(&ge, vec![Leaf(vec![1, 2]), Leaf(vec![3, 4]), Leaf(vec![5])])
            .expect("valid");
        check(codelength(&ge, &te).expect("scored"), want_c);

        // (d) three levels. X = {A={1,2}, B={3,4}}, Y = {C={5,6}, D={7,8}}.
        // Inside: 1-2 w4, 3-4 w4, 5-6 w5, 7-8 w5. Between siblings: 2-3 w2, 6-7 w1.
        // Between X and Y: 4-5 w0.5, 1-8 w1.5. Total strength 2*23 = 46.
        let d_edges = [
            (1, 2, 4.0),
            (3, 4, 4.0),
            (5, 6, 5.0),
            (7, 8, 5.0),
            (2, 3, 2.0),
            (6, 7, 1.0),
            (4, 5, 0.5),
            (1, 8, 1.5),
        ];
        let gd = graph(&[1, 2, 3, 4, 5, 6, 7, 8], &d_edges);
        let td = ModuleTree::new(
            &gd,
            vec![
                Internal(vec![Leaf(vec![1, 2]), Leaf(vec![3, 4])]),
                Internal(vec![Leaf(vec![5, 6]), Leaf(vec![7, 8])]),
            ],
        )
        .expect("valid");
        let t = 46.0;
        // Strengths: 1 5.5, 2 6, 3 6, 4 4.5, 5 5.5, 6 6, 7 6, 8 6.5.
        let p = [5.5, 6.0, 6.0, 4.5, 5.5, 6.0, 6.0, 6.5].map(|s| s / t);
        let (qx, qy) = (2.0 / t, 2.0 / t);
        let (qa, qb, qc, qd) = (3.5 / t, 2.5 / t, 1.5 / t, 2.5 / t);
        let root = l(qx + qy) - l(qx) - l(qy);
        let x = l(qx + qa + qb) - l(qx) - l(qa) - l(qb);
        let y = l(qy + qc + qd) - l(qy) - l(qc) - l(qd);
        let leaf = |q: f64, a: usize, b: usize| l(q + p[a] + p[b]) - l(q) - l(p[a]) - l(p[b]);
        let want_d =
            root + x + y + leaf(qa, 0, 1) + leaf(qb, 2, 3) + leaf(qc, 4, 5) + leaf(qd, 6, 7);
        check(codelength(&gd, &td).expect("scored"), want_d);

        // The same leaves scored flat must differ, so a scorer that flattens cannot pass (d).
        let all_p: f64 = p.iter().map(|&x| l(x)).sum();
        let flat_d = l(qa + qb + qc + qd) - 2.0 * (l(qa) + l(qb) + l(qc) + l(qd)) - all_p
            + l(qa + p[0] + p[1])
            + l(qb + p[2] + p[3])
            + l(qc + p[4] + p[5])
            + l(qd + p[6] + p[7]);
        assert!((want_d - flat_d).abs() > 1e-9);
        let flat = ModuleTree::new(
            &gd,
            vec![
                Leaf(vec![1, 2]),
                Leaf(vec![3, 4]),
                Leaf(vec![5, 6]),
                Leaf(vec![7, 8]),
            ],
        )
        .expect("valid");
        check(codelength(&gd, &flat).expect("scored"), flat_d);
    }

    #[test]
    fn codelength_refuses_a_tree_from_another_graph() {
        let small = graph(&[1, 2], &[(1, 2, 1.0)]);
        let big = graph(&[1, 2, 3], &[(1, 2, 1.0), (2, 3, 1.0)]);
        let t = ModuleTree::one_module(&big).expect("valid");
        assert_eq!(
            codelength(&small, &t),
            Err(TreeError::UnknownNode { key: 3 })
        );
    }
}
