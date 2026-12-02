//! Planted-partition recovery and the disconnected-graph probe, through the public surface only.

use mapeq::{
    Graph, Module, ModuleTree, TreeError, Weight, codelength, detect, hierarchical,
    split_disconnected, two_level,
};

fn l(x: f64) -> f64 {
    if x > 0.0 { x * x.log2() } else { 0.0 }
}

fn unit() -> Weight {
    Weight::new(1.0).expect("valid")
}

/// Four blocks of eight nodes, complete inside. Blocks `b` and `c` share exactly one edge, from
/// node `c` of block `b` to node `b` of block `c`. Written by rule, no generator.
fn planted() -> Graph<u32> {
    let mut edges = Vec::new();
    for b in 0..4u32 {
        for x in 0..8 {
            for y in x + 1..8 {
                edges.push((b * 8 + x, b * 8 + y, unit()));
            }
        }
        for c in b + 1..4 {
            edges.push((b * 8 + c, c * 8 + b, unit()));
        }
    }
    Graph::build((0..32).collect(), edges).expect("valid")
}

fn plant(g: &Graph<u32>) -> ModuleTree<u32> {
    ModuleTree::new(
        g,
        (0..4u32)
            .map(|b| Module::Leaf((b * 8..b * 8 + 8).collect()))
            .collect(),
    )
    .expect("valid")
}

#[test]
fn planted_partition_is_recovered_exactly() {
    let g = planted();
    let want = plant(&g);

    // 112 clique edges + 6 bridges: total strength 236. Per block: five nodes of strength 7,
    // three of strength 8, visit rate 59/236, exit 3/236.
    let t = 236.0;
    let nodes = 4.0 * (5.0 * l(7.0 / t) + 3.0 * l(8.0 / t));
    let plant_bits = l(12.0 / t) - 8.0 * l(3.0 / t) - nodes + 4.0 * l(62.0 / t);
    let one_bits = -nodes;

    let got_plant = codelength(&g, &want).expect("scored");
    let got_one = codelength(&g, &ModuleTree::one_module(&g).expect("valid")).expect("scored");
    assert!(
        (got_plant - plant_bits).abs() <= 1e-12,
        "{got_plant} vs {plant_bits}"
    );
    assert!(
        (got_one - one_bits).abs() <= 1e-12,
        "{got_one} vs {one_bits}"
    );
    assert!(plant_bits < one_bits);
    println!("plant {plant_bits:.12} bits, one module {one_bits:.12} bits");

    assert_eq!(two_level(&g).expect("has flow"), want);
    assert_eq!(hierarchical(&g).expect("has flow"), want);
    assert_eq!(detect(&g).expect("has flow"), want);
}

#[test]
fn disconnected_graph_is_well_defined() {
    // Two triangles with no edge between them, plus an edgeless node.
    let edges = vec![
        (1, 2, unit()),
        (2, 3, unit()),
        (1, 3, unit()),
        (4, 5, unit()),
        (5, 6, unit()),
        (4, 6, unit()),
    ];
    let g = Graph::build(vec![1, 2, 3, 4, 5, 6, 7], edges).expect("valid");

    let got = detect(&g).expect("has flow");
    let want = ModuleTree::new(
        &g,
        vec![
            Module::Leaf(vec![1, 2, 3]),
            Module::Leaf(vec![4, 5, 6]),
            Module::Leaf(vec![7]),
        ],
    )
    .expect("valid");
    assert_eq!(got, want);

    // One module over both triangles splits into two parts of one child each; each part is that
    // child, never a module wrapping it.
    let joined = ModuleTree::new(
        &g,
        vec![
            Module::Internal(vec![
                Module::Leaf(vec![1, 2, 3]),
                Module::Leaf(vec![4, 5, 6]),
            ]),
            Module::Leaf(vec![7]),
        ],
    )
    .expect("valid");
    assert_eq!(split_disconnected(&g, &joined).expect("valid"), want);

    // No flow crosses between components, so the index codebook is used at rate 0 and each
    // triangle's codebook costs plogp(1/2) - 3 plogp(1/6) = (log2 3) / 2. The edgeless node
    // has visit rate 0 and costs nothing.
    let bits = codelength(&g, &got).expect("scored");
    assert!(bits.is_finite());
    assert!((bits - 3f64.log2()).abs() <= 1e-12, "{bits}");
    let one = codelength(&g, &ModuleTree::one_module(&g).expect("valid")).expect("scored");
    assert!((one - 6f64.log2()).abs() <= 1e-12, "{one}");

    let edgeless = Graph::build(vec![1, 2], Vec::<(u32, u32, Weight)>::new()).expect("valid");
    assert_eq!(detect(&edgeless), Err(TreeError::NoFlow));
    let empty = Graph::build(Vec::<u32>::new(), Vec::new()).expect("valid");
    assert_eq!(detect(&empty), Err(TreeError::NoFlow));
}
