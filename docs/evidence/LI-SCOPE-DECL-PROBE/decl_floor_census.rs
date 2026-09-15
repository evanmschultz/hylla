//! SCRATCH PROBE (LI-SCOPE-DECL-PROBE) — INV-065 declaration-floor census.
//! Production `FileParser::parse_file` blocks vs a hand-written per-grammar
//! construct -> CST-kind map, over real corpora. Not part of the repo.

use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use bage::parser::{Adapter, Lang, Node, ParserPort};
use camino::Utf8PathBuf;
use hylla_ingest::parser::FileParser;

const REPO: &str = "/Users/evanschultz/Developer/hylla/hylla/main";
const OUT: &str = "/private/tmp/claude-501/-Users-evanschultz-Developer-hylla-hylla-main/8a4d2c23-3928-47a8-93ff-483092322b04/scratchpad/census_raw_output.txt";

macro_rules! p {
    ($o:expr, $($t:tt)*) => {{
        let s = format!($($t)*);
        println!("{s}");
        $o.push_str(&s);
        $o.push('\n');
    }};
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
enum C {
    Module,
    Import,
    Type,
    ConstVar,
    Field,
    Func,
}
const ALL_C: [C; 6] = [C::Module, C::Import, C::Type, C::ConstVar, C::Field, C::Func];

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug, Hash)]
enum G {
    Rust,
    Go,
    Python,
    Ts,
    Js,
}

enum Exp {
    Name(String),
    Grouped,
    Na,
}

struct Cons {
    c: C,
    exp: Exp,
    ranges: Vec<(usize, usize)>,
}

#[derive(Default)]
struct Row {
    occ: usize,
    covered: usize,
    uncovered: usize,
    mis_cover: usize,
    mis_body: usize,
    grouped: usize,
    na: usize,
    na_empty_name: usize,
    samples_uncov: Vec<String>,
    samples_mis: Vec<String>,
}

fn text(n: &Node, src: &[u8]) -> String {
    if n.end_byte < n.start_byte || n.end_byte > src.len() {
        return String::new();
    }
    String::from_utf8_lossy(&src[n.start_byte..n.end_byte]).into_owned()
}

fn named_kids<'a>(n: &'a Node) -> impl Iterator<Item = &'a Node> {
    n.children.iter().filter(|c| c.named)
}

fn first_of(n: &Node, kinds: &[&str], src: &[u8]) -> Option<String> {
    named_kids(n)
        .find(|c| kinds.contains(&c.kind.as_str()))
        .map(|c| text(c, src))
}

fn exp_of(o: Option<String>) -> Exp {
    match o {
        Some(s) => Exp::Name(s),
        None => Exp::Grouped,
    }
}

const PROP: [&str; 6] = [
    "property_identifier",
    "private_property_identifier",
    "string",
    "number",
    "computed_property_name",
    "identifier",
];

fn in_scope(anc: &[&str], scopes: &[&str]) -> bool {
    anc.iter().any(|a| scopes.contains(a))
}

fn classify(g: G, n: &Node, anc: &[&str], src: &[u8]) -> Option<Cons> {
    let k = n.kind.as_str();
    let r = vec![(n.start_byte, n.end_byte)];
    let parent = anc.last().copied().unwrap_or("");
    let gparent = if anc.len() >= 2 { anc[anc.len() - 2] } else { "" };
    let mk = |c: C, exp: Exp| Some(Cons { c, exp, ranges: r.clone() });
    match g {
        G::Rust => match k {
            "mod_item" => mk(C::Module, exp_of(first_of(n, &["identifier"], src))),
            "use_declaration" | "extern_crate_declaration" => mk(C::Import, Exp::Na),
            "struct_item" | "enum_item" | "union_item" | "trait_item" | "type_item" => {
                mk(C::Type, exp_of(first_of(n, &["type_identifier"], src)))
            }
            "const_item" | "static_item"
                if !in_scope(anc, &["function_item", "closure_expression"]) =>
            {
                mk(C::ConstVar, exp_of(first_of(n, &["identifier"], src)))
            }
            "field_declaration" => mk(C::Field, exp_of(first_of(n, &["field_identifier"], src))),
            "enum_variant" => mk(C::Field, exp_of(first_of(n, &["identifier"], src))),
            "function_item" | "function_signature_item" => {
                mk(C::Func, exp_of(first_of(n, &["identifier"], src)))
            }
            _ => None,
        },
        G::Go => {
            let fscope = ["function_declaration", "method_declaration", "func_literal"];
            match k {
                "package_clause" => mk(C::Module, exp_of(first_of(n, &["package_identifier"], src))),
                "import_declaration" => mk(C::Import, Exp::Na),
                "type_declaration" => {
                    let names: Vec<String> = named_kids(n)
                        .filter(|c| c.kind == "type_spec" || c.kind == "type_alias")
                        .filter_map(|c| first_of(c, &["type_identifier"], src))
                        .collect();
                    mk(C::Type, names_exp(names))
                }
                "const_declaration" | "var_declaration" if !in_scope(anc, &fscope) => {
                    let mut specs: Vec<&Node> = Vec::new();
                    for c in named_kids(n) {
                        if c.kind.ends_with("_spec") {
                            specs.push(c);
                        } else if c.kind.ends_with("_spec_list") {
                            specs.extend(named_kids(c).filter(|s| s.kind.ends_with("_spec")));
                        }
                    }
                    let names: Vec<String> = specs
                        .iter()
                        .flat_map(|s| named_kids(s).filter(|x| x.kind == "identifier").map(|x| text(x, src)))
                        .collect();
                    mk(C::ConstVar, names_exp(names))
                }
                "field_declaration" => {
                    let names: Vec<String> = named_kids(n)
                        .filter(|c| c.kind == "field_identifier")
                        .map(|c| text(c, src))
                        .collect();
                    if names.is_empty() {
                        // embedded field: own identifier = the embedded type name
                        let t = named_kids(n).find_map(|c| {
                            if c.kind == "type_identifier" {
                                Some(text(c, src))
                            } else {
                                named_kids(c)
                                    .filter(|x| x.kind == "type_identifier")
                                    .last()
                                    .map(|x| text(x, src))
                            }
                        });
                        mk(C::Field, exp_of(t))
                    } else {
                        mk(C::Field, names_exp(names))
                    }
                }
                "method_elem" | "method_spec" => mk(C::Func, exp_of(first_of(n, &["field_identifier"], src))),
                "function_declaration" => mk(C::Func, exp_of(first_of(n, &["identifier"], src))),
                "method_declaration" => mk(C::Func, exp_of(first_of(n, &["field_identifier"], src))),
                _ => None,
            }
        }
        G::Python => match k {
            "import_statement" | "import_from_statement" | "future_import_statement" => {
                mk(C::Import, Exp::Na)
            }
            "class_definition" => mk(C::Type, exp_of(first_of(n, &["identifier"], src))),
            "function_definition" => mk(C::Func, exp_of(first_of(n, &["identifier"], src))),
            "assignment" if parent == "expression_statement" => {
                let c = if gparent == "module" {
                    C::ConstVar
                } else if gparent == "block" && anc.len() >= 3 && anc[anc.len() - 3] == "class_definition" {
                    C::Field
                } else {
                    return None;
                };
                let left = named_kids(n).next();
                let exp = match left {
                    Some(l) if l.kind == "identifier" => Exp::Name(text(l, src)),
                    _ => Exp::Grouped,
                };
                // visit() additionally accepts the parent expression_statement range
                Some(Cons { c, exp, ranges: r.clone() })
            }
            _ => None,
        },
        G::Ts | G::Js => {
            let fscope = [
                "function_declaration",
                "generator_function_declaration",
                "method_definition",
                "arrow_function",
                "function_expression",
                "function",
                "generator_function",
                "class_static_block",
            ];
            match k {
                "internal_module" | "module" if g == G::Ts => {
                    mk(C::Module, exp_of(first_of(n, &["identifier", "nested_identifier", "string"], src)))
                }
                "import_statement" => mk(C::Import, Exp::Na),
                "interface_declaration" | "type_alias_declaration" | "enum_declaration"
                | "abstract_class_declaration"
                    if g == G::Ts =>
                {
                    mk(C::Type, exp_of(first_of(n, &["type_identifier", "identifier"], src)))
                }
                "class_declaration" => {
                    mk(C::Type, exp_of(first_of(n, &["type_identifier", "identifier"], src)))
                }
                "lexical_declaration" | "variable_declaration" if !in_scope(anc, &fscope) => {
                    let names: Vec<Option<String>> = named_kids(n)
                        .filter(|c| c.kind == "variable_declarator")
                        .map(|d| named_kids(d).next().filter(|x| x.kind == "identifier").map(|x| text(x, src)))
                        .collect();
                    let exp = if names.len() == 1 {
                        match &names[0] {
                            Some(s) => Exp::Name(s.clone()),
                            None => Exp::Grouped, // destructuring pattern
                        }
                    } else {
                        Exp::Grouped
                    };
                    mk(C::ConstVar, exp)
                }
                "public_field_definition" | "field_definition" | "property_signature" => {
                    mk(C::Field, exp_of(first_of(n, &PROP, src)))
                }
                "property_identifier" if parent == "enum_body" => mk(C::Field, Exp::Name(text(n, src))),
                "enum_assignment" => mk(C::Field, exp_of(first_of(n, &PROP, src))),
                "function_declaration" | "generator_function_declaration" | "function_signature" => {
                    mk(C::Func, exp_of(first_of(n, &["identifier"], src)))
                }
                "method_definition" | "method_signature" | "abstract_method_signature" => {
                    mk(C::Func, exp_of(first_of(n, &PROP, src)))
                }
                _ => None,
            }
        }
    }
}

fn names_exp(names: Vec<String>) -> Exp {
    match names.len() {
        1 => Exp::Name(names.into_iter().next().unwrap()),
        _ => Exp::Grouped,
    }
}

fn mapped_kinds(g: G) -> &'static [&'static str] {
    match g {
        G::Rust => &[
            "mod_item", "use_declaration", "extern_crate_declaration", "struct_item", "enum_item",
            "union_item", "trait_item", "type_item", "const_item", "static_item",
            "field_declaration", "enum_variant", "function_item", "function_signature_item",
        ],
        G::Go => &[
            "package_clause", "import_declaration", "type_declaration", "const_declaration",
            "var_declaration", "field_declaration", "method_elem", "method_spec",
            "function_declaration", "method_declaration",
        ],
        G::Python => &[
            "import_statement", "import_from_statement", "future_import_statement",
            "class_definition", "function_definition", "assignment",
        ],
        G::Ts => &[
            "internal_module", "module", "import_statement", "interface_declaration",
            "type_alias_declaration", "enum_declaration", "class_declaration",
            "abstract_class_declaration", "lexical_declaration", "variable_declaration",
            "public_field_definition", "property_signature", "property_identifier(enum_body)",
            "enum_assignment", "function_declaration", "generator_function_declaration",
            "function_signature", "method_definition", "method_signature",
            "abstract_method_signature",
        ],
        G::Js => &[
            "import_statement", "class_declaration", "lexical_declaration",
            "variable_declaration", "field_definition", "function_declaration",
            "generator_function_declaration", "method_definition",
        ],
    }
}

fn walk_files(root: &Path, exts: &[&str], out: &mut Vec<PathBuf>) {
    let Ok(rd) = std::fs::read_dir(root) else { return };
    let mut ents: Vec<_> = rd.flatten().collect();
    ents.sort_by_key(|e| e.path());
    for e in ents {
        let p = e.path();
        let Ok(ft) = e.file_type() else { continue };
        let name = e.file_name().to_string_lossy().into_owned();
        if ft.is_dir() {
            if ["target", "node_modules", "__pycache__", ".git", "vendor", "dist"].contains(&name.as_str()) {
                continue;
            }
            walk_files(&p, exts, out);
        } else if ft.is_file() {
            if let Some(x) = p.extension().and_then(|x| x.to_str()) {
                if exts.contains(&x) {
                    out.push(p);
                }
            }
        }
    }
}

struct BlockInfo {
    kind: String,
    name: String,
    used: bool,
}

/// (lang, emitted block kind, CST parent kind) -> (count, nonempty-name count,
/// misnamed-vs-parent-construct count [nonempty name != parent ident], samples)
type Body = BTreeMap<(G, String, String), (usize, usize, usize, Vec<String>)>;

#[allow(clippy::too_many_arguments)]
fn visit(
    g: G,
    n: &Node,
    anc: &mut Vec<String>,
    src: &[u8],
    path: &str,
    by_range: &HashMap<(usize, usize), Vec<usize>>,
    blocks: &mut [BlockInfo],
    rows: &mut BTreeMap<(G, C), Row>,
    kind_rows: &mut BTreeMap<(G, String), Row>,
    body: &mut Body,
    parent_cons: Option<(C, Option<String>)>,
) {
    for c in &n.children {
        let anc_ref: Vec<&str> = anc.iter().map(String::as_str).collect();
        let cons = if c.named { classify(g, c, &anc_ref, src) } else { None };
        let mut this_parent = None;
        let line = c.start_point.row + 1;
        if c.named {
            if let Some(ids) = by_range.get(&(c.start_byte, c.end_byte)) {
                for &i in ids {
                    if blocks[i].kind == c.kind {
                        blocks[i].used = true;
                        if cons.is_none() {
                            // unmapped emitted block: attribute to CST parent construct
                            let pk = anc_ref.last().copied().unwrap_or("").to_string();
                            let e = body.entry((g, c.kind.clone(), pk)).or_default();
                            e.0 += 1;
                            if !blocks[i].name.is_empty() {
                                e.1 += 1;
                                if let Some((pc, Some(pname))) = &parent_cons {
                                    if blocks[i].name != *pname {
                                        e.2 += 1;
                                        rows.entry((g, *pc)).or_default().mis_body += 1;
                                    }
                                }
                            }
                            if e.3.len() < 2 {
                                e.3.push(format!(
                                    "{path}:{line} {} name={:?} parent_construct={:?}",
                                    c.kind, blocks[i].name, parent_cons
                                ));
                            }
                        }
                    }
                }
            }
        }
        if let Some(cons) = cons {
            let row = rows.entry((g, cons.c)).or_default();
            let kr = kind_rows.entry((g, c.kind.clone())).or_default();
            let mut ranges = cons.ranges.clone();
            if g == G::Python && c.kind == "assignment" {
                ranges.push((n.start_byte, n.end_byte)); // parent expression_statement
            }
            let mut covering: Vec<usize> = Vec::new();
            for rg in &ranges {
                if let Some(ids) = by_range.get(rg) {
                    covering.extend(ids.iter().copied());
                }
            }
            for r in [&mut *row, &mut *kr] {
                r.occ += 1;
                if covering.is_empty() {
                    r.uncovered += 1;
                    if r.samples_uncov.len() < 2 {
                        let t = text(c, src);
                        let first = t.lines().next().unwrap_or("").chars().take(70).collect::<String>();
                        r.samples_uncov.push(format!("{path}:{line} {} `{first}`", c.kind));
                    }
                } else {
                    r.covered += 1;
                    match &cons.exp {
                        Exp::Name(e) => {
                            if !covering.iter().any(|&i| blocks[i].name == *e) {
                                r.mis_cover += 1;
                                if r.samples_mis.len() < 3 {
                                    let got: Vec<String> = covering
                                        .iter()
                                        .map(|&i| format!("{}={:?}", blocks[i].kind, blocks[i].name))
                                        .collect();
                                    r.samples_mis.push(format!("{path}:{line} expected={e:?} got={got:?}"));
                                }
                            }
                        }
                        Exp::Grouped => r.grouped += 1,
                        Exp::Na => {
                            r.na += 1;
                            if covering.iter().all(|&i| blocks[i].name.is_empty()) {
                                r.na_empty_name += 1;
                            }
                        }
                    }
                }
            }
            this_parent = Some((
                cons.c,
                match &cons.exp {
                    Exp::Name(s) => Some(s.clone()),
                    _ => None,
                },
            ));
        }
        anc.push(c.kind.clone());
        visit(g, c, anc, src, path, by_range, blocks, rows, kind_rows, body, this_parent);
        anc.pop();
    }
}

#[test]
fn decl_floor_census() {
    let mut o = String::new();
    let home = std::env::var("HOME").unwrap();
    let corpora: Vec<(G, &str, String, Vec<&str>)> = vec![
        (G::Rust, "Rust", format!("{REPO}/crates"), vec!["rs"]),
        (G::Go, "Go", format!("{home}/Developer/hylla/laslig/main"), vec!["go"]),
        (G::Python, "Python", format!("{REPO}/scripts"), vec!["py"]),
        (G::Python, "Python", format!("{REPO}/.claude/skills"), vec!["py"]),
        (G::Ts, "TS/TSX", format!("{REPO}/app/src"), vec!["ts", "tsx", "mts", "cts"]),
        (G::Js, "JavaScript", format!("{home}/Developer/hylla/lagom/main"), vec!["js", "mjs", "cjs", "jsx"]),
        (G::Js, "JavaScript", format!("{REPO}/app/scripts"), vec!["js", "mjs", "cjs", "jsx"]),
    ];
    let parser = FileParser::new();
    let adapter = Adapter::new();
    let mut rows: BTreeMap<(G, C), Row> = BTreeMap::new();
    let mut kind_rows: BTreeMap<(G, String), Row> = BTreeMap::new();
    let mut body: Body = BTreeMap::new();
    let mut files: BTreeMap<G, (usize, Vec<String>)> = BTreeMap::new();
    let mut errors: Vec<String> = Vec::new();
    let mut orphans = 0usize;
    let mut total_blocks: BTreeMap<G, usize> = BTreeMap::new();
    let mut lang_files: BTreeMap<String, usize> = BTreeMap::new();

    for (g, label, root, exts) in &corpora {
        let mut list = Vec::new();
        walk_files(Path::new(root), exts, &mut list);
        p!(o, "CORPUS {label} root={root} files={}", list.len());
        if *g == G::Js {
            for f in &list {
                p!(o, "   FILE {}", f.display());
            }
        }
        let fe = files.entry(*g).or_default();
        fe.0 += list.len();
        fe.1.push(format!("{root}({})", list.len()));
        for f in list {
            let ps = f.to_string_lossy().into_owned();
            let lang = Lang::for_path(&ps);
            *lang_files.entry(format!("{lang}")).or_default() += 1;
            let ok_lang = matches!(
                (g, lang),
                (G::Rust, Lang::Rust)
                    | (G::Go, Lang::Go)
                    | (G::Python, Lang::Python)
                    | (G::Ts, Lang::TypeScript)
                    | (G::Ts, Lang::Tsx)
                    | (G::Js, Lang::JavaScript)
            );
            assert!(ok_lang, "routing {ps} -> {lang}");
            let parsed = match parser.parse_file(&Utf8PathBuf::from(ps.clone())) {
                Ok(pf) => pf,
                Err(e) => {
                    errors.push(format!("{ps}: {e}"));
                    continue;
                }
            };
            let src = std::fs::read(&f).unwrap();
            let tree = adapter.parse(lang, &src).unwrap();
            let mut blocks: Vec<BlockInfo> = parsed
                .blocks
                .iter()
                .map(|b| BlockInfo { kind: b.kind.clone(), name: b.name.clone(), used: false })
                .collect();
            *total_blocks.entry(*g).or_default() += blocks.len();
            let mut by_range: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
            for (i, b) in parsed.blocks.iter().enumerate() {
                by_range
                    .entry((b.locator.start_byte as usize, b.locator.end_byte as usize))
                    .or_default()
                    .push(i);
            }
            let mut anc = vec![tree.root.kind.clone()];
            visit(*g, &tree.root, &mut anc, &src, &ps, &by_range, &mut blocks, &mut rows, &mut kind_rows, &mut body, None);
            orphans += blocks.iter().filter(|b| !b.used).count();
        }
    }

    p!(o, "\nPARSE_ERRORS={} ORPHAN_BLOCKS(no same-kind same-range CST node)={orphans}", errors.len());
    for e in &errors {
        p!(o, "  ERR {e}");
    }
    p!(o, "LANG_FILES {lang_files:?}");
    for (g, (n, roots)) in &files {
        p!(o, "FILES {g:?} total={n} roots={roots:?} blocks_emitted={}", total_blocks.get(g).copied().unwrap_or(0));
    }
    p!(o, "\nTABLE lang|construct|files|occ|covered|uncovered|misnamed_cover|misnamed_body|grouped_multi_ident|name_na(empty_name)");
    for g in [G::Rust, G::Go, G::Python, G::Ts, G::Js] {
        for c in ALL_C {
            let nfiles = files.get(&g).map(|f| f.0).unwrap_or(0);
            match rows.get(&(g, c)) {
                Some(r) => p!(
                    o,
                    "ROW {g:?}|{c:?}|{nfiles}|{}|{}|{}|{}|{}|{}|{}({})",
                    r.occ, r.covered, r.uncovered, r.mis_cover, r.mis_body, r.grouped, r.na, r.na_empty_name
                ),
                None => p!(o, "ROW {g:?}|{c:?}|{nfiles}|0|0|0|0|0|0|0(0)"),
            }
        }
    }
    p!(o, "\nKINDS lang|kind|occ|covered|uncovered|misnamed_cover|grouped|na(empty)");
    for ((g, k), r) in &kind_rows {
        p!(
            o,
            "KIND {g:?}|{k}|{}|{}|{}|{}|{}|{}({})",
            r.occ, r.covered, r.uncovered, r.mis_cover, r.grouped, r.na, r.na_empty_name
        );
        for s in &r.samples_uncov {
            p!(o, "   UNCOV {s}");
        }
        for s in &r.samples_mis {
            p!(o, "   MIS {s}");
        }
    }
    p!(o, "\nUNMAPPED_EMITTED lang|block_kind|cst_parent|count|nonempty_name|misnamed_vs_parent_construct");
    for ((g, k, pk), (n, named, mis, samples)) in &body {
        p!(o, "UNM {g:?}|{k}|{pk}|{n}|{named}|{mis}");
        if *mis > 0 || *g != G::Rust {
            for s in samples {
                p!(o, "   S {s}");
            }
        }
    }
    for g in [G::Rust, G::Go, G::Python, G::Ts, G::Js] {
        p!(o, "MAPPED_KINDS {g:?} {:?}", mapped_kinds(g));
    }
    std::fs::write(OUT, &o).unwrap();
    assert!(files.values().all(|f| f.0 > 0), "every language needs a non-empty corpus");
}
