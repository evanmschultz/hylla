//! The minimisation claim over a family of block graphs: `detect` never describes the walk at more
//! bits than either trivial partition, and never wraps a lone child.

use mapeq::{Graph, Module, ModuleTree, Weight, codelength, detect};

/// Knuth's MMIX LCG. Fixed seeds, so every run scores the same graphs.
struct Lcg(u64);

impl Lcg {
    fn next(&mut self, bound: u64) -> u64 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % bound
    }
}

/// `blocks` blocks of `size` nodes. A pair is joined when a draw under 100 falls below `dense`
/// inside a block, below `sparse` across blocks.
fn block_graph(blocks: u32, size: u32, dense: u64, sparse: u64, salt: u64) -> Graph<u32> {
    let mut rng = Lcg(salt.wrapping_mul(0x9E37_79B9_7F4A_7C15) ^ 0x2545_F491_4F6C_DD1D);
    let n = blocks * size;
    let mut edges = Vec::new();
    for i in 0..n {
        for j in i + 1..n {
            let limit = if i / size == j / size { dense } else { sparse };
            if rng.next(100) < limit {
                let w = 1.0 + 0.37 * rng.next(5) as f64;
                edges.push((i, j, Weight::new(w).expect("finite")));
            }
        }
    }
    Graph::build((0..n).collect(), edges).expect("valid")
}

fn singletons(graph: &Graph<u32>) -> ModuleTree<u32> {
    ModuleTree::new(
        graph,
        graph
            .nodes()
            .iter()
            .map(|&k| Module::Leaf(vec![k]))
            .collect(),
    )
    .expect("valid")
}

fn lone_children(module: &Module<u32>) -> usize {
    match module {
        Module::Leaf(_) => 0,
        Module::Internal(children) => {
            usize::from(children.len() == 1) + children.iter().map(lone_children).sum::<usize>()
        }
    }
}

#[test]
fn detect_never_loses_to_a_trivial_partition() {
    // `planted`: in-block density far above cross-block, so one module is beatable and `detect`
    // must beat it. The two weak shapes sit near the resolution limit, where one module may be the
    // best there is, so only the bounds bind them.
    let shapes: [(u32, u32, u64, u64, bool); 6] = [
        (4, 6, 80, 4, true),
        (3, 8, 70, 8, true),
        (6, 4, 90, 2, true),
        (2, 12, 50, 20, false),
        (5, 5, 40, 30, false),
        (8, 3, 95, 1, true),
    ];
    let mut checked = 0;
    let mut strictly_better = 0;
    for salt in 0..6u64 {
        for &(b, s, d, sp, planted) in &shapes {
            let graph = block_graph(b, s, d, sp, salt);
            let got = detect(&graph).expect("has flow");
            let bits = codelength(&graph, &got).expect("scored");
            let one = codelength(&graph, &ModuleTree::one_module(&graph).expect("valid"))
                .expect("scored");
            let each = codelength(&graph, &singletons(&graph)).expect("scored");
            let at = format!("blocks {b} size {s} dense {d} sparse {sp} salt {salt}");
            assert!(
                bits <= one,
                "{at}: detect {bits} worse than one module {one}"
            );
            assert!(
                bits <= each,
                "{at}: detect {bits} worse than singletons {each}"
            );
            assert_eq!(
                got.children().iter().map(lone_children).sum::<usize>(),
                0,
                "{at}: {got:?}"
            );
            if planted {
                assert!(
                    bits < one,
                    "{at}: detect {bits} did not beat one module {one}"
                );
            }
            checked += 1;
            if bits < one {
                strictly_better += 1;
            }
        }
    }
    println!("{checked} graphs; detect strictly beat one module on {strictly_better}");
    assert_eq!(checked, 36);
    // Positive control: graphs with no structure to find would pass the bounds vacuously.
    assert!(
        strictly_better >= 24,
        "only {strictly_better} graphs had structure found"
    );
}
