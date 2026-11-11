//! Every kind ingest mints and then SUMMARIZES reaches a prompt body written
//! for it.
//!
//! The code builder mints a node kind as `code.<block.kind>`, where `block.kind`
//! is the GRAMMAR's own node kind (`function_item`, `pair`, `line`) — not a
//! semantic name. So a suite that hand-lists kinds proves nothing about what the
//! parser emits: here the population is PARSED out of fixtures, and the totality
//! claim is ranged over the per-language unit DECLARATION the same ingest
//! classifies against.
//!
//! RESOLVING IS NOT COVERAGE. A namespace fallback makes every lookup succeed,
//! so "the resolver answered" grades nothing — it passes for a kind nothing maps.
//! The grade here is that a SUMMARIZED kind reaches a `summarize` key the shipped
//! registry actually supplies; a graph-only kind is never summarized and owes no
//! body, which is why the fallback may legitimately require none.
//!
//! The registry is the shipped asset itself rather than a second list, and the
//! grader carries a control: an unmapped kind must be REFUSED by the same
//! function that accepts the mapped ones, or the loops below pass for any input.

use std::collections::{BTreeMap, BTreeSet};

use bage::parser::Lang;
use camino::Utf8PathBuf;
use hylla_config::cascade::Cascade;
use hylla_config::layers::Layer;
use hylla_config::prompts::{
    PROMPT_TAXONOMY_DEFAULTS_TOML, resolve_declared_node_types, resolve_node_type,
};
use hylla_ingest::FileParser;
use hylla_model::UnitClass;

/// One fixture: the file written into the generated directory plus the ROUTE it
/// is there to exercise. The route label rides on the fixture, never on the
/// kinds — the kinds are read back out of a real parse.
struct Fixture {
    name: &'static str,
    route: &'static str,
    body: &'static str,
}

/// One fixture per language the shipped unit declaration covers, so the parsed
/// population spans the declaration rather than a corner of it.
const FIXTURES: &[Fixture] = &[
    Fixture {
        name: "lib.rs",
        route: "code",
        body: r#"
pub const LIMIT: usize = 4;
pub static NAME: &str = "hylla";
pub type Alias = usize;
pub union Pair { left: usize }
pub struct Holder { pub field: usize }
pub enum Choice { One, Two }
pub trait Speak { fn speak(&self) -> usize; }
impl Speak for Holder { fn speak(&self) -> usize { self.field } }
pub mod inner { pub fn nested() -> usize { 1 } }
unsafe extern "C" { pub fn external(); }
pub fn free() -> usize { LIMIT }
macro_rules! shout { () => { 1 }; }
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
        name: "sample.go",
        route: "code",
        body: r#"
package main

type Holder struct{ Field int }

type Speaker interface {
	Speak() int
}

func (h Holder) Speak() int { return h.Field }

func Free() int { return 1 }
"#,
    },
    Fixture {
        name: "sample.ts",
        route: "code",
        body: r#"
export type Alias = number;
export enum Choice { One, Two }
export interface Speaker { speak(): number; new (x: number): Speaker; }
export abstract class Base { abstract speak(): number; static { Base.seen = 1; } static seen = 0; }
export class Holder extends Base { speak(): number { return 1; } }
export function free(): number { return 1; }
export const arrow = (): number => 2;
export const expr = function (): number { return 3; };
export function* gen(): Generator<number> { yield 1; }
export declare function ambient(): number;
namespace Inner { export const x = 1; }
declare module "outer" { const y: number; }
"#,
    },
    Fixture {
        name: "view.tsx",
        route: "code",
        body: r#"
export function View(): JSX.Element { return <div />; }
export class Holder { speak(): number { return 1; } }
"#,
    },
    Fixture {
        name: "sample.js",
        route: "code",
        body: r#"
export class Holder { speak() { return 1; } static { Holder.seen = 1; } }
export function free() { return 1; }
export const arrow = () => 2;
export const expr = function () { return 3; };
export function* gen() { yield 1; }
"#,
    },
    Fixture {
        name: "sheet.css",
        route: "data",
        body: r#"
.one { color: red; }
.two { color: blue; }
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
        name: "page.html",
        route: "data",
        body: "<html><body><p>hi</p></body></html>\n",
    },
    Fixture {
        name: "feed.xml",
        route: "data",
        body: "<root><child>hi</child></root>\n",
    },
    Fixture {
        name: "conf.yaml",
        route: "data",
        body: "outer:\n  inner: 1\nother: 2\n",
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

/// Every `(node_type, action)` the shipped prompt assets supply under the
/// default group — read off the assets, so a key this test accepts is one a
/// fresh install really seeds.
fn shipped_summarize_keys() -> BTreeSet<String> {
    hylla_workflow::defaults::shipped_prompts()
        .expect("shipped prompt assets parse")
        .into_iter()
        .filter(|p| p.group == hylla_settings::DEFAULT_PROFILE.as_str() && p.action == "summarize")
        .map(|p| p.node_type)
        .collect()
}

/// Grades one raw kind that ingest SUMMARIZES: it must reach a declared semantic
/// type carrying a `summarize` key the registry supplies.
///
/// Returns the reason on refusal so a caller can name the kind AND the stage.
fn grade_summarized(
    raw: &str,
    cascade: &Cascade,
    registry: &BTreeSet<String>,
) -> Result<String, String> {
    let settings = BTreeMap::new();
    let resolved = resolve_node_type(raw, cascade, &settings)
        .map_err(|err| format!("the declared taxonomy refuses it: {err}"))?;
    let semantic = resolved.value.semantic;
    let required = resolved
        .value
        .required
        .into_iter()
        .find(|r| r.action == "summarize")
        .ok_or_else(|| {
            format!("it lands on semantic kind {semantic:?}, which requires no summarize template")
        })?;
    if !registry.contains(&required.key) {
        return Err(format!(
            "it requires summarize template {key:?}, which no shipped prompt supplies",
            key = required.key
        ));
    }
    Ok(required.key)
}

/// The control on the grader: a kind no entry maps must be REFUSED, or every
/// assertion built on `grade_summarized` holds for any input.
#[test]
fn an_unmapped_minted_kind_is_refused_and_a_mapped_one_is_accepted() {
    let cascade = shipped_cascade();
    let registry = shipped_summarize_keys();

    let refused = grade_summarized("code.deliberately_unmapped_kind", &cascade, &registry);
    assert!(
        refused.is_err(),
        "an unmapped kind was graded as covered ({refused:?}) — the check cannot fail, so it \
         proves nothing about the mapped kinds"
    );

    let accepted = grade_summarized("code.function_item", &cascade, &registry)
        .expect("a mapped, registry-backed kind must be accepted");
    assert!(
        !accepted.is_empty(),
        "acceptance returned no template key, so the grade is vacuous"
    );
}

/// TOTALITY over the declaration: every kind the shipped per-language rules
/// class as a unit or a container is summarized by ingest, so every one of them
/// owes a body. Ranged over the declaration rather than over fixtures, because a
/// fixture set can only ever reach the kinds someone remembered to write.
#[test]
fn every_declared_summarized_kind_reaches_a_registered_prompt() {
    let cascade = shipped_cascade();
    let registry = shipped_summarize_keys();
    let rules = hylla_settings::shipped_unit_rules().expect("shipped unit rules parse");
    assert!(!rules.is_empty(), "nothing was inspected");

    let mut graded = 0usize;
    let mut gaps: Vec<String> = Vec::new();
    for language in &rules {
        for (kind, class) in language.iter() {
            if class == UnitClass::GraphOnly {
                continue;
            }
            graded += 1;
            // The file holder is declared under its own minted kind; every
            // other declared kind is a grammar kind the builder prefixes.
            let raw = if kind == hylla_model::node::SOURCE_FILE_KIND {
                kind.to_string()
            } else {
                format!("code.{kind}")
            };
            if let Err(why) = grade_summarized(&raw, &cascade, &registry) {
                gaps.push(format!(
                    "{lang}/{kind} ({class:?}) mints {raw} and is summarized, but {why}",
                    lang = language.language()
                ));
            }
        }
    }

    assert!(graded > 0, "no summarized kind was graded");
    assert!(
        gaps.is_empty(),
        "{n} of {graded} summarized kinds reach no prompt body:\n  {joined}",
        n = gaps.len(),
        joined = gaps.join("\n  ")
    );
}

/// Every EXACT entry in the taxonomy — the file nodes, the markdown spine, the
/// paged document spine, the containers above a file — owes a body the registry
/// supplies. Ranged over the declaration, so an entry added without a template
/// is caught where it is written rather than where a model waits on it.
///
/// The namespace fallbacks are skipped by construction: a fallback absorbs the
/// graph-only kinds that are never summarized, and requiring a body of it would
/// demand a prompt for a node no agent is ever offered.
#[test]
fn every_exact_taxonomy_entry_reaches_a_registered_prompt() {
    let cascade = shipped_cascade();
    let registry = shipped_summarize_keys();
    let declared = resolve_declared_node_types(&cascade).expect("shipped taxonomy resolves");

    let mut graded = 0usize;
    let mut gaps: Vec<String> = Vec::new();
    for raw in declared.value.keys() {
        if raw.ends_with(".*") {
            continue;
        }
        graded += 1;
        if let Err(why) = grade_summarized(raw, &cascade, &registry) {
            gaps.push(format!("{raw} is declared, but {why}"));
        }
    }

    assert!(graded > 0, "no exact entry was graded");
    assert!(
        gaps.is_empty(),
        "{n} of {graded} declared kinds reach no prompt body:\n  {joined}",
        n = gaps.len(),
        joined = gaps.join("\n  ")
    );
}

/// The text routes mint fixed kinds no grammar or unit declaration names, so
/// neither loop above reaches them. Every kind each route's builder really
/// mints is summarized (the enrichment policy classes them all), so each owes
/// an entry and a body. Read off real builds, never a hand list.
#[test]
fn every_text_route_kind_reaches_a_registered_prompt() {
    use hylla_ingest::builder::plain;

    let cascade = shipped_cascade();
    let registry = shipped_summarize_keys();
    let artifact = hylla_model::ArtifactRef::new("example/text", "main").expect("artifact");
    let snapshot = hylla_model::Snapshot::committed(1).expect("snapshot");
    let axes = hylla_model::AxisWindows::open(hylla_ingest::testing::first_gitless_position())
        .expect("fixture axes");
    let size = hylla_ingest::SplitSize::checked_against_cap(
        std::num::NonZeroUsize::new(16).expect("positive"),
        u64::MAX,
    )
    .expect("under any cap");
    let builds = [
        plain::build_plain_text(
            &artifact,
            snapshot,
            axes,
            camino::Utf8Path::new("notes.txt"),
            b"first paragraph\n\nsecond one here\n",
            size,
        ),
        plain::build_jsonl(
            &artifact,
            snapshot,
            axes,
            camino::Utf8Path::new("rows.jsonl"),
            b"{\"a\":1}\n",
        ),
        plain::build_dotenv(
            &artifact,
            snapshot,
            axes,
            camino::Utf8Path::new(".env.example"),
            b"# where the API lives\nAPI_URL=\n",
        ),
    ];

    let mut kinds = BTreeSet::new();
    for build in builds {
        let out = build.expect("each fixture builds");
        kinds.extend(out.nodes.iter().map(|n| n.core.kind.as_str().to_owned()));
    }
    assert_eq!(
        kinds.len(),
        6,
        "every route mints a file and a piece kind: {kinds:?}"
    );
    let gaps: Vec<String> = kinds
        .iter()
        .filter_map(|raw| {
            grade_summarized(raw, &cascade, &registry)
                .err()
                .map(|why| format!("{raw} is minted, but {why}"))
        })
        .collect();
    assert!(gaps.is_empty(), "{}", gaps.join("\n"));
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
    let registry = shipped_summarize_keys();
    let rules: BTreeMap<String, hylla_model::UnitRules> = hylla_settings::shipped_unit_rules()
        .expect("shipped unit rules parse")
        .into_iter()
        .map(|r| (r.language().to_owned(), r))
        .collect();

    let mut per_route: BTreeMap<&str, Vec<String>> = BTreeMap::new();
    let mut summarized = 0usize;
    let mut gaps: Vec<String> = Vec::new();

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

        let language = rules.get(parsed.lang.name()).unwrap_or_else(|| {
            panic!(
                "{path} parsed as {lang}, which the shipped unit declaration does not cover",
                lang = parsed.lang.name()
            )
        });

        for block in &parsed.blocks {
            // The code builder's own naming convention: `code.<grammar kind>`.
            let raw = format!("code.{kind}", kind = block.kind);
            let class = language
                .classify(&block.kind)
                .unwrap_or_else(|err| panic!("{path} mints a kind ingest cannot class: {err}"));
            if class != UnitClass::GraphOnly {
                summarized += 1;
                if let Err(why) = grade_summarized(&raw, &cascade, &registry) {
                    gaps.push(format!("{path} mints {raw} ({class:?}), but {why}"));
                }
            }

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

    assert!(
        summarized > 0,
        "no fixture minted a summarized kind, so this proves nothing about prompt coverage"
    );
    assert!(
        gaps.is_empty(),
        "{n} minted summarized kinds reach no prompt body:\n  {joined}",
        n = gaps.len(),
        joined = gaps.join("\n  ")
    );

    for (route, kinds) in &per_route {
        println!("fixture coverage — {route} route: {kinds:?}");
    }
    println!(
        "fixture coverage — {summarized} summarized kinds graded across {n} files",
        n = files.len()
    );
}
