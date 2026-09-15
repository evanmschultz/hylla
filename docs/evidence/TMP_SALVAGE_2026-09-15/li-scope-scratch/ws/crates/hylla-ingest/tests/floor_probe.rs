//! SCRATCH PROBE for LI-SCOPE planning (outside the repository). Prints, per fixture language,
//! every tier-1 block (`read_blocks`) and every tier-2 site (`tier2_sites`) the production
//! `FileParser` yields, so declaration-floor and control-flow node emission can be read off real
//! bage v0.8.7 output rather than assumed.
use hylla_ingest::parser::FileParser;
use tempfile::TempDir;

const FIXTURES: &[(&str, &str)] = &[
    (
        "probe.rs",
        "use std::fs::File;\nmod m {\n    pub fn inner() {}\n}\nstruct S {\n    f: i32,\n}\nenum E {\n    A,\n}\ntrait T {\n    fn t(&self);\n}\ntype Alias = i32;\nconst C: i32 = 1;\nstatic ST: i32 = 2;\nimpl S {\n    fn m(&self) {}\n}\nfn f(x: i32) -> i32 {\n    let h = File::open(\"x\");\n    if x > 0 {\n        drop(h);\n        return 1;\n    }\n    match x {\n        0 => 2,\n        _ => 3,\n    };\n    for _i in 0..3 {}\n    while false {}\n    loop {\n        break;\n    }\n    4\n}\n",
    ),
    (
        "probe.go",
        "package p\n\nimport \"os\"\n\ntype S struct {\n\tF int\n}\n\ntype I interface {\n\tM()\n}\n\nconst C = 1\n\nvar V = 2\n\nfunc (s S) M() {}\n\nfunc f(x int) int {\n\th, _ := os.Open(\"x\")\n\tdefer h.Close()\n\tif x > 0 {\n\t\treturn 1\n\t}\n\tswitch x {\n\tcase 0:\n\t\treturn 2\n\t}\n\tfor i := 0; i < 3; i++ {\n\t}\n\treturn 3\n}\n",
    ),
    (
        "probe.py",
        "import os\nfrom x import y\n\nX = 1\n\nclass K:\n    a = 1\n\n    def m(self):\n        pass\n\ndef f(x):\n    h = open('f')\n    if x:\n        h.close()\n        return 1\n    for i in []:\n        pass\n    while False:\n        pass\n    with open('g') as g:\n        pass\n    try:\n        pass\n    except ValueError:\n        raise\n    return 2\n",
    ),
    (
        "probe.ts",
        "import { a } from \"b\";\ninterface I {\n  f: number;\n}\ntype T = number;\nenum E {\n  A,\n}\nconst C = 1;\nlet v = 2;\nnamespace N {\n  export const z = 1;\n}\nclass K {\n  f = 1;\n  m() {}\n}\nfunction f(x: number) {\n  if (x) {\n    return 1;\n  }\n  switch (x) {\n    case 0:\n      break;\n  }\n  for (;;) {\n    break;\n  }\n  throw new Error(\"e\");\n}\n",
    ),
    (
        "probe.js",
        "import { a } from \"b\";\nconst C = 1;\nclass K {\n  m() {}\n}\nfunction f(x) {\n  if (x) {\n    return 1;\n  }\n  for (;;) {\n    break;\n  }\n}\n",
    ),
    (
        "probe.c",
        "#include <stdio.h>\n#include <stdlib.h>\n\nstruct S {\n    int f;\n};\n\nenum E { A };\n\ntypedef int T;\n\nstatic const int C = 1;\n\nint f(int x) {\n    FILE *h = fopen(\"x\", \"r\");\n    char *p = malloc(1);\n    if (x) {\n        fclose(h);\n        free(p);\n        return 1;\n    }\n    for (;;) {\n        break;\n    }\n    switch (x) {\n    case 0:\n        break;\n    }\n    return 0;\n}\n",
    ),
];

#[test]
fn floor_probe_prints_blocks_and_sites() {
    let dir = TempDir::new().unwrap();
    for (name, src) in FIXTURES {
        let path = camino::Utf8PathBuf::from_path_buf(dir.path().join(name)).unwrap();
        std::fs::write(&path, src).unwrap();
        let parsed = FileParser::new().parse_file(&path).unwrap();
        println!("=== {name} lang={:?} blocks={} sites={}", parsed.lang, parsed.blocks.len(), parsed.sites.len());
        for b in &parsed.blocks {
            println!(
                "BLOCK {name} kind={} name={:?} lines={}-{}",
                b.kind, b.name, b.locator.start_line, b.locator.end_line
            );
        }
        for s in &parsed.sites {
            println!("SITE {name} family={:?} kind={} name={:?}", s.family, s.kind, s.name);
        }
    }
}
