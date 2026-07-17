//! XH1 acceptance: drive the [`hylla_ingest::resolve`] module-path resolver
//! against every X0 golden and lock its verdicts.
//!
//! Every golden `resolved` edge must bind to the file its module path *names*
//! (single-hop: `hops[0]` when the edge chases a re-export chain, else
//! `to_file`); every golden `ambiguous` site must yield its enumerated typed
//! [`AmbiguityReason`], never a fabricated path. Site-level classes
//! (dynamic/conditional/go-dot) are fed via their [`SiteKind`] exactly as the
//! extraction unit will classify them; the two structural classes (namespace
//! package, vendoring) are decided by the resolver from the file set alone.
//!
//! Shares the X0 corpus loader/schema (no re-derivation) per its own doc note.
//! `allow(dead_code)`: the shared schema exposes fields (`notes`, edge `kind`,
//! ...) this binary does not read but the loader's own integrity test does.
#[allow(dead_code)]
#[path = "xfile_fixtures.rs"]
mod xfile;

use std::collections::BTreeSet;
use std::fs;

use camino::{Utf8Path, Utf8PathBuf};
use hylla_ingest::resolve::{AmbiguityReason, Language, Project, Resolution, SiteKind, resolve};
use pretty_assertions::assert_eq;
use xfile::{AmbiguousClass, Golden, lang_dir};

/// Maps a golden's `language` label to the resolver's [`Language`].
fn language_of(golden: &Golden) -> Language {
    match golden.language.as_str() {
        "rust" => Language::Rust,
        "typescript" => Language::TypeScript,
        "python" => Language::Python,
        "go" => Language::Go,
        other => panic!("unknown golden language {other:?}"),
    }
}

/// Builds the resolver [`Project`] for a language corpus: the golden file set
/// plus the on-disk `go.mod` / `tsconfig.json` config that language needs.
fn project_for(lang: &str, golden: &Golden) -> Project {
    let dir = lang_dir(lang);
    let files: BTreeSet<Utf8PathBuf> = golden.files.iter().map(Utf8PathBuf::from).collect();
    let mut project = Project::new(files);
    let go_mod = dir.join("go.mod");
    if go_mod.exists() {
        project = project.with_go_mod(&fs::read_to_string(&go_mod).expect("read go.mod"));
    }
    let tsconfig = dir.join("tsconfig.json");
    if tsconfig.exists() {
        project = project
            .with_tsconfig(&fs::read_to_string(&tsconfig).expect("read tsconfig"))
            .expect("fixture tsconfig parses");
    }
    project
}

/// The module path the resolver receives for a golden edge. Languages that
/// embed the symbol in the specifier (Rust) pass it as-written; Python's
/// bare-package submodule import (`from . import core`, specifier `.`) is
/// normalised to the effective `.core` the extractor will hand over.
fn module_path_for(lang: Language, specifier: &str, to_symbol: &str) -> String {
    if lang == Language::Python && specifier == "." {
        format!(".{to_symbol}")
    } else {
        specifier.to_string()
    }
}

#[test]
fn every_resolved_edge_binds_to_its_named_module_file() {
    for lang in xfile::XFILE_LANGS {
        let golden = xfile::load_golden(&lang_dir(lang));
        let language = language_of(&golden);
        let project = project_for(lang, &golden);

        for edge in &golden.resolved {
            // Single-hop expectation: the file the specifier literally names.
            let expected = edge
                .hops
                .first()
                .cloned()
                .unwrap_or_else(|| edge.to_file.clone());
            let module_path = module_path_for(language, &edge.specifier, &edge.to_symbol);
            let got = resolve(
                language,
                Utf8Path::new(&edge.from_file),
                &module_path,
                SiteKind::Static,
                &project,
            );
            assert_eq!(
                got,
                Resolution::Resolved(Utf8PathBuf::from(&expected)),
                "{lang}: {} `{}` should bind {expected}",
                edge.from_file,
                edge.specifier
            );
        }
    }
}

#[test]
fn every_ambiguous_site_yields_its_typed_reason() {
    for lang in xfile::XFILE_LANGS {
        let golden = xfile::load_golden(&lang_dir(lang));
        let language = language_of(&golden);
        let project = project_for(lang, &golden);

        for site in &golden.ambiguous {
            // Site-level classes carry a SiteKind the extractor supplies; the
            // structural classes are decided from the file set (SiteKind::Static
            // + a module path derived from the site text).
            let (site_kind, module_path, expected) = match site.class {
                AmbiguousClass::DynamicDispatch => (
                    SiteKind::Dynamic,
                    String::new(),
                    AmbiguityReason::DynamicDispatch,
                ),
                AmbiguousClass::ConditionalImport => (
                    SiteKind::Conditional,
                    String::new(),
                    AmbiguityReason::ConditionalImport,
                ),
                AmbiguousClass::GoDotImport => {
                    (SiteKind::GoDot, String::new(), AmbiguityReason::GoDotImport)
                }
                AmbiguousClass::PythonNamespacePackage => (
                    SiteKind::Static,
                    package_of_from_import(&site.site),
                    AmbiguityReason::NamespacePackage,
                ),
                AmbiguousClass::Vendoring => (
                    SiteKind::Static,
                    site.site.trim().trim_matches('"').to_string(),
                    AmbiguityReason::Vendoring,
                ),
            };
            let got = resolve(
                language,
                Utf8Path::new(&site.from_file),
                &module_path,
                site_kind,
                &project,
            );
            assert_eq!(
                got,
                Resolution::Ambiguous(expected),
                "{lang}: {} `{}` should be Ambiguous({expected:?})",
                site.from_file,
                site.site
            );
        }
    }
}

/// Extracts the package name from a `from <pkg> import ...` site.
fn package_of_from_import(site: &str) -> String {
    site.trim()
        .strip_prefix("from ")
        .and_then(|rest| rest.split_whitespace().next())
        .unwrap_or(site)
        .to_string()
}

#[test]
fn unresolvable_relative_specifier_is_typed_never_fabricated() {
    // A relative (in-project) path that names no walked file must yield a typed
    // UnwalkedTarget verdict, never a guessed path and never mislabelled External.
    let files: BTreeSet<Utf8PathBuf> = ["consumer.ts"].iter().map(Utf8PathBuf::from).collect();
    let project = Project::new(files);
    let got = resolve(
        Language::TypeScript,
        Utf8Path::new("consumer.ts"),
        "./does_not_exist",
        SiteKind::Static,
        &project,
    );
    assert_eq!(got, Resolution::Ambiguous(AmbiguityReason::UnwalkedTarget));
}
