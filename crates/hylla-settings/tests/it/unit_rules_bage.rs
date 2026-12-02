//! Every node kind the real parser emits for the sample artifact must be
//! declared by the shipped unit rules: an undeclared kind would otherwise reach
//! ingest with no rule saying whether to embed or summarize it.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

use bage::inspect::{open_file, read_blocks};
use bage::tier2::tier2_sites;
use hylla_settings::SettingsDb;

/// The languages this fixture corpus carries, code and non-code alike: a repo's
/// `go.mod`, README and manifests reach the frontier just as its source does.
/// NOT the seeded set — totality over every `bage::Lang` is graded by
/// `hylla-ingest`'s `unit_rules_cover_every_parser_kind`, which reads the kinds
/// through the ingest lookup rather than off bage directly.
const FIXTURE_LANGUAGES: [&str; 14] = [
    "css",
    "go",
    "gomod",
    "html",
    "javascript",
    "json",
    "markdown",
    "python",
    "rust",
    "toml",
    "tsx",
    "typescript",
    "xml",
    "yaml",
];

fn sample_files(dir: &Path, out: &mut Vec<PathBuf>) {
    for entry in std::fs::read_dir(dir).expect("read fixture dir") {
        let path = entry.expect("dir entry").path();
        if path.is_dir() {
            sample_files(&path, out);
        } else {
            out.push(path);
        }
    }
}

/// The kinds ingest can mint from one file: declaration blocks plus tier-2
/// statement-level sites, the latter under bage's own family spelling.
fn emitted_kinds(path: &Path) -> (String, BTreeSet<String>) {
    let opened = open_file(path.to_str().expect("utf8 path")).expect("bage parses sample");
    let mut kinds: BTreeSet<String> = read_blocks(&opened, false)
        .into_iter()
        .map(|b| b.kind)
        .collect();
    for site in tier2_sites(&opened) {
        let family = serde_json::to_value(site.family).expect("family serializes");
        kinds.insert(family.as_str().expect("family is a string").to_string());
    }
    (opened.lang.name().to_string(), kinds)
}

#[tokio::test]
async fn every_bage_kind_in_foundation_fixture_classifies_once() {
    let db = SettingsDb::open_in_memory().await.expect("open");
    db.seed_default_unit_rules().await.expect("seed");

    let root = Path::new(hylla_config::source_root::test_package_dir_str())
        .join("tests/fixtures/unit_rules");
    let mut files = Vec::new();
    sample_files(&root, &mut files);

    let mut seen: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
    for file in &files {
        let (lang, kinds) = emitted_kinds(file);
        seen.entry(lang).or_default().extend(kinds);
    }
    let langs: Vec<&str> = seen.keys().map(String::as_str).collect();
    assert_eq!(
        langs, FIXTURE_LANGUAGES,
        "every language this corpus carries has a parsed sample"
    );

    let mut undeclared = Vec::new();
    for (lang, kinds) in &seen {
        assert!(!kinds.is_empty(), "{lang} sample emitted no kinds");
        let rules = db.unit_rules(lang).await.expect("load rules");
        for kind in kinds {
            if let Err(e) = rules.classify(kind) {
                undeclared.push(e.to_string());
            }
        }
    }
    assert!(
        undeclared.is_empty(),
        "undeclared kinds:\n{}",
        undeclared.join("\n")
    );
}
