//! Every raw code kind these fixtures actually mint reaches a declared entry.
//!
//! The code builder mints a node kind as `code.<block.kind>`, where `block.kind`
//! is the GRAMMAR's own node kind (`function_item`, `pair`, `line`) — not a
//! semantic name. So the taxonomy's exact entries cannot be what makes the
//! `code.*` namespace total, and a suite that hand-lists kinds proves nothing
//! about what the parser emits. Here the population is PARSED out of fixtures
//! and every observed key is put to the public resolver.
//!
//! COVERAGE, NOT A UNIVERSAL. The `code.*` outline set is open — it grows with
//! every grammar bage ships and with every grammar upstream changes — so this
//! locks the kinds THESE fixtures exercise and claims nothing beyond them. A
//! future parser change is caught only where it moves output these fixtures
//! reach.
//!
//! The resolver is fed a DECLARATION cascade, never a compiled fold (DL-195):
//! what the test asserts is that the shipped declaration answers for the
//! observed kinds, so an operator redeclaring the taxonomy moves the answer.

use std::collections::BTreeMap;

use bage::parser::Lang;
use camino::Utf8PathBuf;
use hylla_config::cascade::Cascade;
use hylla_config::layers::Layer;
use hylla_config::prompts::{PROMPT_TAXONOMY_DEFAULTS_TOML, resolve_node_type};
use hylla_ingest::FileParser;

/// One fixture: the file written into the generated directory plus the ROUTE it
/// is there to exercise. The route label rides on the fixture, never on the
/// kinds — the kinds are read back out of a real parse.
struct Fixture {
    name: &'static str,
    route: &'static str,
    body: &'static str,
}

/// Code, data and text-fallback routes. Rust and Python go through the outline
/// predicate, TOML/JSON through the data-block kinds, and the extension-less
/// text file through the grammar-free per-line fallback.
const FIXTURES: &[Fixture] = &[
    Fixture {
        name: "lib.rs",
        route: "code",
        body: r#"
pub const LIMIT: usize = 4;
pub static NAME: &str = "hylla";
pub type Alias = usize;

pub struct Holder {
    pub field: usize,
}

pub enum Choice {
    One,
    Two,
}

pub trait Speak {
    fn speak(&self) -> usize;
}

impl Speak for Holder {
    fn speak(&self) -> usize {
        self.field
    }
}

pub mod inner {
    pub fn nested() -> usize {
        1
    }
}

pub fn free() -> usize {
    LIMIT
}

macro_rules! shout {
    () => {
        1
    };
}
"#,
    },
    Fixture {
        name: "sample.py",
        route: "code",
        body: r#"
class Holder:
    def speak(self):
        return 1


def free():
    return 2
"#,
    },
    Fixture {
        name: "config.toml",
        route: "data",
        body: r#"
bare = 1

[table]
inner = "value"
"#,
    },
    Fixture {
        name: "data.json",
        route: "data",
        body: r#"
{ "outer": { "inner": 1 }, "other": 2 }
"#,
    },
    Fixture {
        name: "notes",
        route: "text-fallback",
        body: "first line\nsecond line\n",
    },
];

/// The cascade a shipped install resolves against: the taxonomy declaration and
/// nothing else, read through the same reader an operator's file goes through.
fn shipped_cascade() -> Cascade {
    let mut cascade = Cascade::new();
    cascade.push(Layer::defaults(PROMPT_TAXONOMY_DEFAULTS_TOML).expect("shipped taxonomy parses"));
    cascade
}

#[test]
fn prompt_taxonomy_covers_minted_kinds() {
    let dir = tempfile::tempdir().expect("tempdir");
    let root = Utf8PathBuf::from_path_buf(dir.path().to_path_buf()).expect("utf8 tempdir");
    for fixture in FIXTURES {
        std::fs::write(root.join(fixture.name), fixture.body).expect("write fixture");
    }

    // Enumerated off DISK rather than off `FIXTURES`, so what is parsed is
    // whatever the directory holds.
    let mut files: Vec<Utf8PathBuf> = std::fs::read_dir(&root)
        .expect("read fixture dir")
        .map(|entry| {
            Utf8PathBuf::from_path_buf(entry.expect("dir entry").path()).expect("utf8 fixture path")
        })
        .collect();
    files.sort();
    assert_eq!(
        files.len(),
        FIXTURES.len(),
        "the generated fixture directory does not hold every fixture"
    );

    let parser = FileParser::new();
    let cascade = shipped_cascade();
    let settings = BTreeMap::new();

    let mut per_route: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut observed = 0usize;

    for path in &files {
        let file_name = path.file_name().expect("fixture file name");
        let route = FIXTURES
            .iter()
            .find(|fixture| fixture.name == file_name)
            .map(|fixture| fixture.route)
            .expect("every file in the generated dir is a declared fixture");

        let parsed = parser
            .parse_file(path)
            .unwrap_or_else(|err| panic!("{path} did not parse: {err}"));

        // Vacuity guard: a fixture that mints nothing would let its route pass
        // while exercising no kind at all.
        assert!(
            !parsed.blocks.is_empty(),
            "{path} ({route} route, lang {lang}) produced no blocks, so it exercises no kind",
            lang = parsed.lang.name(),
        );
        if parsed.lang == Lang::Text {
            assert_eq!(
                route, "text-fallback",
                "{path} routed to the grammar-free fallback but is labelled {route}"
            );
        }

        for block in &parsed.blocks {
            // The code builder's own naming convention: `code.<grammar kind>`.
            let raw = format!("code.{kind}", kind = block.kind);
            observed += 1;

            resolve_node_type(&raw, &cascade, &settings).unwrap_or_else(|err| {
                panic!(
                    "{path} ({route} route) mints raw kind {raw}, which the declared taxonomy \
                     refuses: {err}"
                )
            });

            let seen = per_route.entry(route).or_default();
            if !seen.contains(&raw) {
                seen.push(raw);
            }
        }
    }

    for fixture in FIXTURES {
        assert!(
            per_route.contains_key(fixture.route),
            "the {route} route contributed no kind, so its coverage claim is vacuous",
            route = fixture.route,
        );
    }

    for (route, kinds) in &per_route {
        println!("fixture coverage — {route} route: {kinds:?}");
    }
    println!(
        "fixture coverage — {observed} minted kinds resolved across {n} files",
        n = files.len()
    );
}
