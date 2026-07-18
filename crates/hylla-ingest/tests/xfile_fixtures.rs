//! X0: cross-file resolution fixture corpora loader + integrity lock.
//!
//! Owns the serde schema for the per-language golden expectation files under
//! `tests/fixtures/xfile/<lang>/expected.json` and the helpers that load a
//! corpus. The integrity test here is the *inert-fixture* guard: it proves
//! (a) every fixture source file parses through the real [`FileParser`] with
//! no [`hylla_ingest::ParseFileError`], (b) each golden's `files` list is
//! exactly the set of source files on disk, (c) every file reference inside a
//! golden points at a file that exists, and (d) the corpus covers all five
//! enumerated LSP-only AMBIGUOUS classes. The resolved-edge / AMBIGUOUS-site
//! data is consumed by the later XH cross-file-resolution units — this file
//! keeps the corpus and its goldens honest until then.
//!
//! Kept as loader *helpers* (pub fns + pub schema) so an XH unit can pull the
//! same corpus via `#[path = "xfile_fixtures.rs"] mod xfile;` without
//! re-deriving the schema — no `src/` surface is added for test-only data.

use std::collections::BTreeSet;
use std::fs;
use std::path::{Path, PathBuf};

use camino::Utf8PathBuf;
use hylla_ingest::FileParser;
use serde::Deserialize;

/// One language's golden expectation file: the parseable file inventory plus
/// the resolved import/export edges and expected-AMBIGUOUS sites the later XH
/// resolver must reproduce.
#[derive(Debug, Deserialize)]
pub struct Golden {
    /// Canonical lowercase language label (`"rust"`, `"typescript"`, ...).
    pub language: String,
    /// Human summary of what the corpus exercises.
    pub description: String,
    /// Load-bearing caveats (same-name distractors, cycles, why a site is
    /// AMBIGUOUS rather than resolved) a future maintainer must not "fix" away.
    pub notes: Vec<String>,
    /// Every source file in the corpus, relative to the language dir with `/`
    /// separators — must equal the set discovered on disk (minus the golden).
    pub files: Vec<String>,
    /// Import/export/re-export edges a correct cross-file resolver must emit.
    pub resolved: Vec<ResolvedEdge>,
    /// Sites that are structurally undecidable by static resolution and must be
    /// reported AMBIGUOUS, never coerced to a guessed edge.
    pub ambiguous: Vec<AmbiguousSite>,
    /// XH3 decl→decl `references` expectations: the body-use edges the reference
    /// pass must emit (`resolved`) and the endpoints it must NEVER emit
    /// (`forbidden`). `#[serde(default)]` so a corpus can predate the section.
    #[serde(default)]
    pub references: ReferencesGolden,
}

/// XH3 golden references section. `resolved` is fully asserted only for the
/// Rust corpus (module normalization is AF10-partial for TS/Go/Py — those
/// positives are SKIP-reported); `forbidden` is HARD-asserted for EVERY
/// language — that is the never-fabricate lock the wave-1 falsifier's two
/// executed counterexamples (qualified-path collision, fn-body-only `use`)
/// exposed the old set-collapsing test could not catch.
#[derive(Debug, Default, Deserialize)]
pub struct ReferencesGolden {
    /// Body-use decl→decl reference edges a correct pass emits.
    #[serde(default)]
    pub resolved: Vec<ReferenceRow>,
    /// Endpoints the pass must NEVER emit. A row with only `to_*` forbids ANY
    /// edge into that decl (same-name distractor); only `from_*` forbids any
    /// edge out of it (AMBIGUOUS site never fabricates); both forbid the exact
    /// pair (shadowed local).
    #[serde(default)]
    pub forbidden: Vec<ForbiddenReference>,
    /// Known-gap notes (AF10 module normalization, AF11 SiteKind) a maintainer
    /// must NOT silently "fix" away — surfaced by the SKIP report.
    #[serde(default)]
    pub known_gaps: Vec<String>,
}

/// One expected decl→decl `references` edge: enclosing FROM decl → imported
/// ORIGIN decl (both `(file, decl name)`; nested decls carry the innermost
/// enclosing decl's name).
#[derive(Debug, Deserialize)]
pub struct ReferenceRow {
    /// File containing the referencing body (relative, `/`-separated).
    pub from_file: String,
    /// Enclosing decl whose body holds the use.
    pub from_decl: String,
    /// File owning the referenced origin decl.
    pub to_file: String,
    /// Referenced origin decl name.
    pub to_decl: String,
    /// Why this reference is decidable (documentation only).
    #[serde(default)]
    pub note: Option<String>,
}

/// A reference edge (or half-edge) the pass must never emit. At least one
/// endpoint pair is present; a present endpoint requires BOTH its file and decl.
#[derive(Debug, Deserialize)]
pub struct ForbiddenReference {
    /// Forbidden FROM file (with `from_decl`), or `None` to match any FROM.
    #[serde(default)]
    pub from_file: Option<String>,
    /// Forbidden FROM decl (with `from_file`), or `None` to match any FROM.
    #[serde(default)]
    pub from_decl: Option<String>,
    /// Forbidden TO file (with `to_decl`), or `None` to match any TO.
    #[serde(default)]
    pub to_file: Option<String>,
    /// Forbidden TO decl (with `to_file`), or `None` to match any TO.
    #[serde(default)]
    pub to_decl: Option<String>,
    /// Why this endpoint must never be a reference (shadow/distractor/AMBIGUOUS).
    pub reason: String,
}

/// A single resolved cross-file edge: the specifier as written, the target
/// file+symbol it binds to, and the re-export chain (`hops`) traversed to reach
/// it (empty for a direct edge).
#[derive(Debug, Deserialize)]
pub struct ResolvedEdge {
    /// File containing the import/export statement (relative, `/`-separated).
    pub from_file: String,
    /// The specifier exactly as written in source (path/module/package spec).
    pub specifier: String,
    /// Local alias bound at the import site, if any (`use x as y`, `import x as y`).
    pub alias: Option<String>,
    /// Whether this is a glob/star/namespace bring-in (`*`, `import * as`).
    pub glob: bool,
    /// Target file the specifier ultimately resolves to.
    pub to_file: String,
    /// Target symbol; `"*"` for glob, `"default"` for a default export,
    /// package/module name for a whole-module import.
    pub to_symbol: String,
    /// Intermediate re-export files chased between `from_file` and `to_file`
    /// (non-empty locks the multi-hop chase, e.g. `["index.ts"]`).
    pub hops: Vec<String>,
    /// Whether the edge is a plain import, a re-export, or a direct export.
    pub kind: EdgeKind,
}

/// A site that static resolution cannot bind, tagged with the enumerated
/// LSP-only class and the reason it is undecidable.
#[derive(Debug, Deserialize)]
pub struct AmbiguousSite {
    /// File containing the undecidable site (relative, `/`-separated).
    pub from_file: String,
    /// The source construct that triggers the ambiguity (as written).
    pub site: String,
    /// Which enumerated LSP-only class this site belongs to.
    pub class: AmbiguousClass,
    /// Why a static resolver cannot pick a single edge here.
    pub reason: String,
}

/// The kind of a resolved cross-file edge. `serde` snake_case: `ReExport`
/// serializes as `"re_export"`.
#[derive(Debug, Deserialize, PartialEq, Eq, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum EdgeKind {
    /// A plain import bringing a name into the importing file.
    Import,
    /// A re-export forwarding another module's name onward.
    ReExport,
    /// A direct export declaration at the definition site.
    Export,
}

/// The closed set of LSP-only ambiguity classes the corpus must cover. A new
/// variant here without a matching fixture fails [`ALL_AMBIGUOUS_CLASSES`]
/// coverage — that is the intended tripwire.
#[derive(Debug, Deserialize, PartialEq, Eq, PartialOrd, Ord, Clone, Copy)]
#[serde(rename_all = "snake_case")]
pub enum AmbiguousClass {
    /// Trait object / virtual dispatch / dynamic `import()` — target bound at runtime.
    DynamicDispatch,
    /// `vendor/` copy vs module cache — source is build-mode-dependent.
    Vendoring,
    /// Python namespace package (no `__init__.py`) — provider is sys.path-dependent.
    PythonNamespacePackage,
    /// Go dot import — exported names enter scope unqualified.
    GoDotImport,
    /// `#[cfg]` / `try/except` / conditional `require` — edge exists only under one config.
    ConditionalImport,
}

/// The five classes the corpus as a whole is required to exercise (coverage
/// tripwire — see the integrity test).
pub const ALL_AMBIGUOUS_CLASSES: [AmbiguousClass; 5] = [
    AmbiguousClass::DynamicDispatch,
    AmbiguousClass::Vendoring,
    AmbiguousClass::PythonNamespacePackage,
    AmbiguousClass::GoDotImport,
    AmbiguousClass::ConditionalImport,
];

/// The four first-drop language corpus subdirectories under `xfile/`.
pub const XFILE_LANGS: [&str; 4] = ["rust", "ts", "py", "go"];

/// Absolute path to a language's corpus directory.
pub fn lang_dir(lang: &str) -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/xfile")
        .join(lang)
}

/// Loads and deserializes a language's `expected.json`, failing loud with the
/// path on any read/parse error (a malformed golden is a hard test failure,
/// never a silent skip).
pub fn load_golden(dir: &Path) -> Golden {
    let path = dir.join("expected.json");
    let raw =
        fs::read_to_string(&path).unwrap_or_else(|e| panic!("read golden {}: {e}", path.display()));
    serde_json::from_str(&raw).unwrap_or_else(|e| panic!("parse golden {}: {e}", path.display()))
}

/// Discovers every source file under `dir` (recursively), relative to `dir`
/// with `/` separators, excluding the `expected.json` golden itself.
pub fn discover_source_files(dir: &Path) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    collect_files(dir, dir, &mut out);
    out
}

fn collect_files(root: &Path, cur: &Path, out: &mut BTreeSet<String>) {
    let entries = fs::read_dir(cur).unwrap_or_else(|e| panic!("read_dir {}: {e}", cur.display()));
    for entry in entries {
        let entry = entry.expect("dir entry");
        let path = entry.path();
        if path.is_dir() {
            collect_files(root, &path, out);
            continue;
        }
        if path.file_name().and_then(|n| n.to_str()) == Some("expected.json") {
            continue;
        }
        let rel = path
            .strip_prefix(root)
            .expect("path under root")
            .to_str()
            .expect("fixture path is valid UTF-8")
            .replace('\\', "/");
        out.insert(rel);
    }
}

#[cfg(test)]
mod tests {
    use pretty_assertions::assert_eq;

    use super::*;

    /// The inert-fixture guard for the whole `xfile` corpus.
    ///
    /// Per language: golden deserializes, its `files` list is byte-exactly the
    /// on-disk source set, every source file parses through the real
    /// [`FileParser`] with no [`hylla_ingest::ParseFileError`], and every file
    /// reference inside the golden (edges + hops + AMBIGUOUS sites) points at a
    /// file that exists. Across the corpus, all five enumerated AMBIGUOUS
    /// classes are covered.
    #[test]
    fn xfile_corpora_parse_and_goldens_are_consistent() {
        let parser = FileParser::new();
        let mut seen_classes = BTreeSet::new();

        for lang in XFILE_LANGS {
            let dir = lang_dir(lang);
            let golden = load_golden(&dir);

            // (b) golden.files == on-disk source set, exactly.
            let on_disk = discover_source_files(&dir);
            let declared: BTreeSet<String> = golden.files.iter().cloned().collect();
            assert_eq!(
                declared, on_disk,
                "{lang}: golden.files must equal the on-disk source set (no orphan, no missing)"
            );
            assert_eq!(
                golden.files.len(),
                declared.len(),
                "{lang}: golden.files has duplicate entries"
            );

            // (a) every source file parses through the real parser.
            for rel in &on_disk {
                let abs = dir.join(rel);
                let utf8 = Utf8PathBuf::from_path_buf(abs).expect("fixture path is valid UTF-8");
                let parsed = parser
                    .parse_file(&utf8)
                    .unwrap_or_else(|e| panic!("{lang}: parse {rel} failed: {e}"));
                assert_eq!(
                    &parsed.file_path, &utf8,
                    "{lang}: parsed path echo mismatch"
                );
            }

            // corpus must carry both resolved edges and AMBIGUOUS sites.
            assert!(
                !golden.resolved.is_empty(),
                "{lang}: golden has no resolved edges"
            );
            assert!(
                !golden.ambiguous.is_empty(),
                "{lang}: golden has no AMBIGUOUS sites"
            );

            // (c) referential integrity: every file reference exists.
            for edge in &golden.resolved {
                assert!(
                    declared.contains(&edge.from_file),
                    "{lang}: resolved.from_file {:?} not in files",
                    edge.from_file
                );
                assert!(
                    declared.contains(&edge.to_file),
                    "{lang}: resolved.to_file {:?} not in files",
                    edge.to_file
                );
                for hop in &edge.hops {
                    assert!(
                        declared.contains(hop),
                        "{lang}: resolved.hop {hop:?} not in files"
                    );
                }
                assert!(
                    !edge.to_symbol.is_empty(),
                    "{lang}: resolved edge from {:?} has empty to_symbol",
                    edge.from_file
                );
            }
            for site in &golden.ambiguous {
                assert!(
                    declared.contains(&site.from_file),
                    "{lang}: ambiguous.from_file {:?} not in files",
                    site.from_file
                );
                seen_classes.insert(site.class);
            }

            // (c') XH3 references referential integrity: every resolved-row file
            // exists; every forbidden row names at least one fully-specified
            // endpoint (file AND decl together), pointing at real files.
            for r in &golden.references.resolved {
                assert!(
                    declared.contains(&r.from_file) && declared.contains(&r.to_file),
                    "{lang}: references.resolved endpoint file not in corpus: {r:?}"
                );
                assert!(
                    !r.from_decl.is_empty() && !r.to_decl.is_empty(),
                    "{lang}: references.resolved row has empty decl: {r:?}"
                );
            }
            for f in &golden.references.forbidden {
                let from_ok = match (&f.from_file, &f.from_decl) {
                    (Some(file), Some(decl)) => {
                        assert!(
                            declared.contains(file),
                            "{lang}: forbidden.from_file {file:?} not in corpus"
                        );
                        assert!(!decl.is_empty(), "{lang}: forbidden.from_decl empty: {f:?}");
                        true
                    }
                    (None, None) => false,
                    _ => {
                        panic!("{lang}: forbidden FROM needs BOTH file and decl or neither: {f:?}")
                    }
                };
                let to_ok = match (&f.to_file, &f.to_decl) {
                    (Some(file), Some(decl)) => {
                        assert!(
                            declared.contains(file),
                            "{lang}: forbidden.to_file {file:?} not in corpus"
                        );
                        assert!(!decl.is_empty(), "{lang}: forbidden.to_decl empty: {f:?}");
                        true
                    }
                    (None, None) => false,
                    _ => panic!("{lang}: forbidden TO needs BOTH file and decl or neither: {f:?}"),
                };
                assert!(
                    from_ok || to_ok,
                    "{lang}: forbidden row specifies no endpoint: {f:?}"
                );
            }

            // (c'') known_gaps NON-EMPTINESS (gate-3 MINOR): every xfile golden
            // routes AF10/AF15 rows into the XH3 SKIP report — those known-gap
            // strings are the ONLY record of the residual/miss classes that are
            // NOT hard-asserted as edges. `#[serde(default)]` let a maintainer
            // silently DELETE every row and stay green; require the section to be
            // non-empty wherever the corpus carries a `references` block so a
            // dropped gap is a hard failure, not an invisible loss of honesty.
            let has_refs =
                !golden.references.forbidden.is_empty() || !golden.references.resolved.is_empty();
            if has_refs {
                assert!(
                    !golden.references.known_gaps.is_empty(),
                    "{lang}: references section present but known_gaps is empty — AF gap rows \
                     must not be silently deleted"
                );
            }
        }

        // (d) whole-corpus coverage of every enumerated AMBIGUOUS class.
        let expected: BTreeSet<AmbiguousClass> = ALL_AMBIGUOUS_CLASSES.into_iter().collect();
        assert_eq!(
            seen_classes, expected,
            "corpus must cover exactly the five enumerated AMBIGUOUS classes"
        );
    }

    /// Locks the multi-hop re-export requirement: rust/ts/py each carry at
    /// least one resolved edge with a non-empty `hops` chain (the >=2-hop
    /// re-export shape); Go has none by language design (documented in its
    /// golden notes, no cycle/re-export syntax).
    #[test]
    fn multi_hop_reexport_present_where_language_supports_it() {
        for lang in ["rust", "ts", "py"] {
            let golden = load_golden(&lang_dir(lang));
            let has_multi_hop = golden.resolved.iter().any(|e| !e.hops.is_empty());
            assert!(
                has_multi_hop,
                "{lang}: expected at least one multi-hop re-export edge"
            );
        }
    }
}
