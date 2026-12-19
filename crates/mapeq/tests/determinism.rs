//! Byte-identical output across input order and across processes.

use mapeq::{Graph, Module, ModuleTree, Weight, codelength, detect};

const CHILD: &str = "MAPEQ_DETERMINISM_CHILD";
const BEGIN: &str = "<<<mapeq-bytes\n";
const END: &str = ">>>mapeq-bytes";

/// Two groups of three 4-cliques over string keys. Clique pairs inside a group share two edges;
/// the groups share one. Symmetric on purpose, so equal-gain ties are common and every tie rule
/// is exercised.
fn edges() -> Vec<(String, String, f64)> {
    let key = |c: u32, i: u32| format!("c{c}n{i}");
    let mut out = Vec::new();
    for c in 0..6 {
        for a in 0..4 {
            for b in a + 1..4 {
                out.push((key(c, a), key(c, b), 1.0));
            }
        }
    }
    for g in 0..2 {
        for x in 0..3 {
            for y in x + 1..3 {
                let (cx, cy) = (g * 3 + x, g * 3 + y);
                out.push((key(cx, 0), key(cy, 3), 1.0));
                out.push((key(cx, 1), key(cy, 2), 1.0));
            }
        }
    }
    out.push((key(0, 0), key(5, 0), 1.0));
    out
}

fn bytes(reverse: bool) -> String {
    let mut nodes: Vec<String> = (0..6)
        .flat_map(|c| (0..4).map(move |i| format!("c{c}n{i}")))
        .collect();
    let mut list: Vec<(String, String, Weight)> = edges()
        .into_iter()
        .map(|(a, b, w)| (a, b, Weight::new(w).expect("valid")))
        .collect();
    if reverse {
        nodes.reverse();
        list.reverse();
        list = list.into_iter().map(|(a, b, w)| (b, a, w)).collect();
    }
    let g = Graph::build(nodes, list).expect("valid");
    detect(&g).expect("has flow").to_canonical_string()
}

const EXPECTED: &str = "\
0 12 4:c0n0 4:c0n1 4:c0n2 4:c0n3 4:c1n0 4:c1n1 4:c1n2 4:c1n3 4:c2n0 4:c2n1 4:c2n2 4:c2n3
0.0 4 4:c0n0 4:c0n1 4:c0n2 4:c0n3
0.1 4 4:c1n0 4:c1n1 4:c1n2 4:c1n3
0.2 4 4:c2n0 4:c2n1 4:c2n2 4:c2n3
1 12 4:c3n0 4:c3n1 4:c3n2 4:c3n3 4:c4n0 4:c4n1 4:c4n2 4:c4n3 4:c5n0 4:c5n1 4:c5n2 4:c5n3
1.0 4 4:c3n0 4:c3n1 4:c3n2 4:c3n3
1.1 4 4:c4n0 4:c4n1 4:c4n2 4:c4n3
1.2 4 4:c5n0 4:c5n1 4:c5n2 4:c5n3
";

#[test]
fn equal_gain_ties_go_to_the_smallest_key() {
    // Triangles {0,1,2} and {4,5,6}; node 3 hangs between them by one unit edge to 2 and one
    // to 4. Its two placements are mirror images, so they score the same, and the tie rule
    // alone picks the module whose smallest key is smaller.
    let w = Weight::new(1.0).expect("valid");
    let edges = vec![
        (0, 1, w),
        (1, 2, w),
        (0, 2, w),
        (4, 5, w),
        (5, 6, w),
        (4, 6, w),
        (2, 3, w),
        (3, 4, w),
    ];
    let g = Graph::build((0..7).collect(), edges).expect("valid");
    let low = ModuleTree::new(
        &g,
        vec![Module::Leaf(vec![0, 1, 2, 3]), Module::Leaf(vec![4, 5, 6])],
    )
    .expect("valid");
    let high = ModuleTree::new(
        &g,
        vec![Module::Leaf(vec![0, 1, 2]), Module::Leaf(vec![3, 4, 5, 6])],
    )
    .expect("valid");
    let (a, b) = (
        codelength(&g, &low).expect("scored"),
        codelength(&g, &high).expect("scored"),
    );
    assert!((a - b).abs() <= 1e-12, "{a} vs {b}");
    assert_eq!(detect(&g).expect("has flow"), low);
}

mod real_program {
    use super::{BEGIN, CHILD, END, EXPECTED, bytes};
    use std::process::Command;

    #[test]
    fn detect_bytes_identical_across_input_order_and_process() {
        let forward = bytes(false);
        if std::env::var_os(CHILD).is_some() {
            println!("{BEGIN}{forward}{END}");
            return;
        }
        assert_eq!(forward, EXPECTED);
        assert_eq!(bytes(true), forward);

        let exe = std::env::current_exe().expect("test binary path");
        let out = Command::new(exe)
            .args([
                "--exact",
                "real_program::detect_bytes_identical_across_input_order_and_process",
                "--nocapture",
            ])
            .env(CHILD, "1")
            .output()
            .expect("child test process runs");
        assert!(out.status.success(), "child failed: {out:?}");
        let stdout = String::from_utf8(out.stdout).expect("utf-8");
        let start = stdout.find(BEGIN).expect("child printed its bytes") + BEGIN.len();
        let end = stdout[start..].find(END).expect("child closed its bytes") + start;
        assert_eq!(&stdout[start..end], forward);
    }
}
