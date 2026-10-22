//! The shipped unit-kind declaration must cover every (language, kind) pair
//! the parser actually emits.
//!
//! A kind with no row is a hard ingest failure by design (§1: Hylla enforces
//! declarations and never guesses), so a grammar the shipped seed does not
//! speak for makes the whole corpus un-ingestable. This test is the gate: it
//! drives the REAL `FileParser` over a committed sample per `bage::Lang`,
//! collects every kind ingest would look up — outline blocks, the synthesized
//! interstitial runs, the tier-2 site families and the per-file holder — and
//! fails naming any pair the seed leaves undeclared.
//!
//! A new grammar cannot ship a silent gap: a `Lang` with no sample fails here
//! before it can reach a corpus.
//!
//! LIMIT, stated because it bounds what a pass means: the samples are the
//! oracle for WHICH kinds a language can emit, and bage selects outline kinds
//! by substring over an open grammar vocabulary, so a construct no sample
//! carries is not checked. Widen the sample when a grammar grows a construct.

use std::collections::{BTreeMap, BTreeSet};

use bage::parser::Lang;
use camino::{Utf8Path, Utf8PathBuf};
use hylla_ingest::parser::FileParser;
use hylla_model::{UnitClass, declared_spelling, node::SOURCE_FILE_KIND};

/// The sample file each language's kinds are read off, relative to the
/// fixture root. One per `Lang::ALL`; a missing entry fails the test.
fn sample_for(lang: Lang) -> &'static str {
    match lang {
        Lang::Go => "sample.go",
        Lang::TypeScript => "sample.ts",
        Lang::Tsx => "sample.tsx",
        Lang::JavaScript => "sample.js",
        Lang::Python => "sample.py",
        Lang::Rust => "sample_rust.rs",
        Lang::Java => "sample.java",
        Lang::C => "sample.c",
        Lang::Cpp => "sample.cpp",
        Lang::CSharp => "sample.cs",
        Lang::Ruby => "sample.rb",
        Lang::Json => "sample.json",
        Lang::Html => "sample.html",
        Lang::Css => "sample.css",
        Lang::Yaml => "sample.yaml",
        Lang::Toml => "sample.toml",
        Lang::Xml => "sample.xml",
        Lang::Makefile => "Makefile",
        Lang::Bash => "sample.bash",
        Lang::Markdown => "sample.md",
        Lang::Text => "sample.txt",
    }
}

fn fixture_root() -> Utf8PathBuf {
    Utf8Path::new(hylla_config::source_root::test_package_dir_str())
        .join("tests/fixtures/unit_kinds")
}

/// Every declaration spelling ingest would look up for `sample`, in the same
/// reading the embedding planner uses (`code.` stripped, tier-2 families
/// lowered to snake_case).
fn emitted_spellings(root: &Utf8Path, sample: &str) -> BTreeSet<String> {
    let parser = FileParser::new();
    let parsed = parser
        .parse_file_in(root, Utf8Path::new(sample))
        .unwrap_or_else(|e| panic!("{sample}: {e}"));
    let mut out = BTreeSet::new();
    // The file holder is always minted, and the language declares its class.
    out.insert(SOURCE_FILE_KIND.to_string());
    for block in &parsed.blocks {
        out.insert(declared_spelling(&block.kind));
    }
    for site in &parsed.sites {
        out.insert(declared_spelling(&format!("{:?}", site.family)));
    }
    if !parsed.gaps.is_empty() {
        out.insert("interstitial".to_string());
    }
    out
}

/// Languages bage parses that the shipped declaration leaves out on purpose:
/// they are outside the MVP language set, so ingest refuses their code as
/// undeclared. Shipping even part of one would let its code ingest.
const NOT_SHIPPED: [Lang; 5] = [Lang::C, Lang::Cpp, Lang::CSharp, Lang::Java, Lang::Ruby];

fn shipped_by_language() -> BTreeMap<String, hylla_model::UnitRules> {
    hylla_settings::shipped_unit_rules()
        .expect("shipped seed parses")
        .into_iter()
        .map(|rules| (rules.language().to_string(), rules))
        .collect()
}

#[test]
fn every_language_bage_parses_has_a_sample() {
    let root = fixture_root();
    let missing: Vec<&str> = Lang::ALL
        .into_iter()
        .filter(|lang| !root.join(sample_for(*lang)).exists())
        .map(Lang::name)
        .collect();
    assert!(
        missing.is_empty(),
        "no unit-kind sample for {missing:?} — a grammar with no sample is a language \
         whose declaration nothing checks"
    );
}

#[test]
fn shipped_seed_declares_every_kind_the_parser_emits() {
    let root = fixture_root();
    let shipped = shipped_by_language();

    let mut undeclared: Vec<String> = Vec::new();
    for lang in Lang::ALL {
        let language = lang.name();
        if NOT_SHIPPED.contains(&lang) {
            assert!(
                !shipped.contains_key(language),
                "{language} is outside the shipped language set, yet the seed declares it"
            );
            continue;
        }
        let Some(rules) = shipped.get(language) else {
            undeclared.push(format!("{language}: no declaration at all"));
            continue;
        };
        for spelling in emitted_spellings(&root, sample_for(lang)) {
            if rules.classify(&spelling).is_err() {
                undeclared.push(format!("{language}/{spelling}"));
            }
        }
    }
    assert!(
        undeclared.is_empty(),
        "the shipped unit-kind seed leaves emitted kinds undeclared, so ingest of a corpus \
         carrying them hard-fails: {undeclared:?}"
    );
}

/// The gate above can only bite if a kind that IS declared is also reachable:
/// a sample emitting nothing would pass it vacuously. Every language must put
/// at least its file holder and one real kind through the lookup.
#[test]
fn every_sample_emits_kinds_the_lookup_actually_classifies() {
    let root = fixture_root();
    let shipped = shipped_by_language();
    for lang in Lang::ALL.into_iter().filter(|l| !NOT_SHIPPED.contains(l)) {
        let rules = shipped.get(lang.name()).expect("declared");
        let spellings = emitted_spellings(&root, sample_for(lang));
        assert!(
            spellings.len() > 1,
            "{}'s sample emits only the file holder — it checks nothing",
            lang.name()
        );
        let classes: BTreeSet<UnitClass> = spellings
            .iter()
            .filter_map(|s| rules.classify(s).ok())
            .collect();
        assert!(
            !classes.is_empty(),
            "{}'s sample classifies nothing",
            lang.name()
        );
    }
}
