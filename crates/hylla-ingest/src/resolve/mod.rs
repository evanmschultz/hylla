//! Static module-path resolver: an import *specifier* → the repo-relative file
//! its module path names, decided purely from the walker's file set + per-
//! language project layout. The XH1 unit (cross-file resolution, first leg).
//!
//! Scope is deliberately ONE hop: a specifier resolves to the file its module
//! path *literally* names, never chasing re-export chains — chain-chasing and
//! symbol binding are later XH units that consume these edges. So a Rust
//! `crate::api::helper` that `api` re-exports from `internal` resolves HERE to
//! `api.rs` (the module the path names), not `internal.rs` (the final symbol
//! home).
//!
//! Fail-loud, never-guess contract:
//! * a specifier that maps to exactly one file → [`Resolution::Resolved`];
//! * one that maps outside the project (std, a third-party crate/package, an
//!   npm bare specifier) → [`Resolution::External`];
//! * one that is structurally undecidable → [`Resolution::Ambiguous`] with a
//!   typed [`AmbiguityReason`], never a fabricated path.
//!
//! Two ambiguity classes are decidable from the module path + file set alone
//! (a Python namespace package with no `__init__.py`; a Go import with a
//! `vendor/` twin). The remaining site-level classes — dynamic `import()` /
//! `&dyn` dispatch, a `#[cfg]`/`try`-gated conditional import, a Go dot-import —
//! carry a resolvable-or-absent module path but an ambiguity that only the
//! *site form* reveals; the extraction unit tags those via [`SiteKind`], and
//! this resolver honours the tag rather than re-deriving it.
//!
//! Purity: the resolver reads only the caller-supplied file set + parsed
//! project config (Go module path, TS `paths` aliases). It never touches the
//! filesystem outside the walked set and never shells out — the untrusted-
//! ingest boundary forbids both. Config text (go.mod / tsconfig.json) is fed
//! in as bytes the caller already walked.

use std::collections::BTreeSet;

use camino::{Utf8Path, Utf8PathBuf};
use serde::Deserialize;
use thiserror::Error;

/// Source language whose module-resolution rules apply. Kept local (not bage's
/// `Lang`) so the resolver stays decoupled from the parser seam and only
/// enumerates the four languages X0 exercises.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Language {
    /// `crate::`-rooted paths over a flat/`mod`-tree file layout.
    Rust,
    /// Relative (`./`, `../`) paths + tsconfig `paths` aliases; bare = external.
    TypeScript,
    /// Dotted relative imports + absolute packages; missing `__init__.py` = ns.
    Python,
    /// `go.mod`-module-rooted package paths; `vendor/` twin = ambiguous.
    Go,
}

/// How a static resolver bound (or refused to bind) an import specifier.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Resolution {
    /// Bound to exactly one project-relative file (the module the path names).
    Resolved(Utf8PathBuf),
    /// Outside the project — a std/third-party crate, npm bare specifier, or a
    /// Go package outside the module with no vendor twin. Not an error: the
    /// edge simply leaves the corpus.
    External,
    /// Structurally undecidable; carries the reason so callers report rather
    /// than coerce to a guessed edge (NO SILENT CAPS / never-guess).
    Ambiguous(AmbiguityReason),
}

/// Why a specifier could not be bound to a single in-corpus file. Mirrors the
/// X0 golden's LSP-only ambiguity taxonomy; the first two are decided by this
/// resolver from the file set, the last three are site-form classifications the
/// extractor supplies via [`SiteKind`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AmbiguityReason {
    /// Python namespace package: the target directory exists but has no
    /// `__init__.py`, so its provider is `sys.path`-dependent / may be split.
    NamespacePackage,
    /// Go import with both a `vendor/` copy and a module-cache origin — the
    /// bound file is build-mode-dependent.
    Vendoring,
    /// Dynamic dispatch / runtime `import()` — the target is bound at runtime
    /// and there is no static module path to resolve.
    DynamicDispatch,
    /// `#[cfg]` / `try`-`except` / ternary-gated import — the edge exists only
    /// under one config a config-blind static resolver cannot assert.
    ConditionalImport,
    /// Go dot-import (`. "pkg"`): the module path resolves, but exported names
    /// enter scope unqualified, so bare identifiers cannot be bound statically.
    GoDotImport,
    /// An in-project specifier (Rust `crate::`, a TS/Python relative import)
    /// that names no file in the walked set — a broken or partial-corpus import.
    /// Reported rather than bound to a guessed path or mislabelled `External`
    /// (relative/`crate::` targets are definitionally inside the project).
    UnwalkedTarget,
    /// Rust `crate::<base>` where BOTH a `src/<base>` module and a bare repo-root
    /// `<base>` twin exist at the same depth. Without a `Cargo.toml` crate-root
    /// anchor the resolver cannot know which is the real module (a flat-root crate
    /// may legitimately vendor a `src/` subtree, or vice-versa), so two live probe
    /// candidates = ambiguity — reported, never silently first-wins on `src/`
    /// (fail-loud / NO SILENT CAPS). Folds into the routed crate-root-anchoring unit.
    CrateRootAmbiguous,
}

/// The syntactic form of the import site, classified upstream by the extractor.
/// Site-level ambiguity (dynamic/conditional/dot) is a property of the *form*,
/// not the module path, so the resolver takes it as input instead of guessing.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SiteKind {
    /// Ordinary static import — resolve the module path structurally.
    Static,
    /// Runtime-target import (`import(name)`) / trait-object dispatch — no
    /// static specifier; always [`AmbiguityReason::DynamicDispatch`].
    Dynamic,
    /// Config-gated import (`#[cfg]`, `try/except`, ternary `require`) — always
    /// [`AmbiguityReason::ConditionalImport`], even though the path would bind.
    Conditional,
    /// Go dot-import — always [`AmbiguityReason::GoDotImport`].
    GoDot,
}

/// Fail-loud config-parse errors. A malformed `tsconfig.json` is surfaced, never
/// silently skipped (a skipped alias map would fabricate `External` verdicts).
#[derive(Debug, Error)]
pub enum ResolveError {
    /// `tsconfig.json` did not parse as the expected JSON shape.
    #[error("malformed tsconfig.json: {0}")]
    Tsconfig(#[source] serde_json::Error),
}

/// A single tsconfig `paths` alias: a pattern with an optional trailing `*`
/// wildcard and its baseUrl-relative replacement templates.
#[derive(Debug, Clone)]
struct TsPathAlias {
    /// Literal prefix before the wildcard (`@app/` for `@app/*`; whole pattern
    /// for a wildcard-less alias).
    prefix: String,
    /// Whether the pattern ended in `*` (captures a suffix substituted into the
    /// replacement's own `*`).
    wildcard: bool,
    /// Replacement templates, baseUrl-relative, each with at most one `*`.
    replacements: Vec<String>,
}

/// Parsed project layout the resolver reads: the walked file inventory plus the
/// per-language roots/aliases needed to bind a specifier. Built once per corpus;
/// pure over the supplied bytes.
#[derive(Debug, Clone)]
pub struct Project {
    /// Every project-relative source path (`/`-separated), as walked.
    files: BTreeSet<Utf8PathBuf>,
    /// Go module path from `go.mod` (`example.com/x`), if a `go.mod` was read.
    go_module: Option<String>,
    /// baseUrl for tsconfig `paths` resolution (project-relative; default `.`).
    ts_base_url: Utf8PathBuf,
    /// tsconfig `paths` aliases, longest-prefix-first for deterministic match.
    ts_paths: Vec<TsPathAlias>,
}

/// Minimal serde view of the tsconfig fields the resolver honours.
#[derive(Debug, Deserialize)]
struct RawTsconfig {
    #[serde(rename = "compilerOptions")]
    compiler_options: Option<RawCompilerOptions>,
}

#[derive(Debug, Deserialize)]
struct RawCompilerOptions {
    #[serde(rename = "baseUrl")]
    base_url: Option<String>,
    paths: Option<std::collections::BTreeMap<String, Vec<String>>>,
}

impl Project {
    /// Builds a layout from the walked file set; no language config yet (Rust /
    /// Python resolution needs none — the crate/package root is the project
    /// root and modules are files under it).
    pub fn new(files: BTreeSet<Utf8PathBuf>) -> Self {
        Self {
            files,
            go_module: None,
            ts_base_url: Utf8PathBuf::from("."),
            ts_paths: Vec::new(),
        }
    }

    /// Records the Go module path parsed from `go.mod` text. `module <path>` is
    /// the only directive read; everything else is ignored (forward-compatible
    /// with `go`/`require` lines).
    pub fn with_go_mod(mut self, text: &str) -> Self {
        for line in text.lines() {
            let line = line.trim();
            if let Some(rest) = line.strip_prefix("module ") {
                self.go_module = Some(rest.trim().to_string());
                break;
            }
        }
        self
    }

    /// Parses `tsconfig.json` for `baseUrl` + `paths`. Fail-loud: malformed JSON
    /// is a typed [`ResolveError::Tsconfig`], never a silent no-alias fallback.
    pub fn with_tsconfig(mut self, text: &str) -> Result<Self, ResolveError> {
        let raw: RawTsconfig = serde_json::from_str(text).map_err(ResolveError::Tsconfig)?;
        if let Some(opts) = raw.compiler_options {
            if let Some(base) = opts.base_url {
                self.ts_base_url = Utf8PathBuf::from(base);
            }
            if let Some(map) = opts.paths {
                let mut aliases: Vec<TsPathAlias> = map
                    .into_iter()
                    .map(|(pattern, replacements)| {
                        let (prefix, wildcard) = match pattern.strip_suffix('*') {
                            Some(p) => (p.to_string(), true),
                            None => (pattern, false),
                        };
                        TsPathAlias {
                            prefix,
                            wildcard,
                            replacements,
                        }
                    })
                    .collect();
                // Longest prefix first → most-specific alias wins deterministically.
                aliases.sort_by_key(|a| std::cmp::Reverse(a.prefix.len()));
                self.ts_paths = aliases;
            }
        }
        Ok(self)
    }

    fn contains(&self, rel: &Utf8Path) -> bool {
        self.files.contains(rel)
    }
}

/// Resolves `module_path` as written at `from_file` under `lang`.
///
/// `module_path` is the module portion of the specifier (the symbol, if the
/// language embeds one — Rust's trailing `::name`, a Python `from . import x`
/// submodule — is normalised in by the caller). `site` is the extractor's
/// syntactic classification; a non-[`SiteKind::Static`] site short-circuits to
/// its typed ambiguity before any path work.
pub fn resolve(
    lang: Language,
    from_file: &Utf8Path,
    module_path: &str,
    site: SiteKind,
    project: &Project,
) -> Resolution {
    match site {
        SiteKind::Dynamic => return Resolution::Ambiguous(AmbiguityReason::DynamicDispatch),
        SiteKind::Conditional => return Resolution::Ambiguous(AmbiguityReason::ConditionalImport),
        SiteKind::GoDot => return Resolution::Ambiguous(AmbiguityReason::GoDotImport),
        SiteKind::Static => {}
    }
    match lang {
        Language::Rust => resolve_rust(module_path, project),
        Language::TypeScript => resolve_ts(from_file, module_path, project),
        Language::Python => resolve_python(from_file, module_path, project),
        Language::Go => resolve_go(module_path, project),
    }
}

/// Rust: `crate::a::b::c` binds to the deepest existing module file among the
/// path's prefixes (`a/b/c.rs` ⊐ `a/b.rs` ⊐ `a.rs`, or the `mod.rs` form),
/// letting the trailing segments be symbols. Non-`crate` roots (std, an extern
/// crate) are [`Resolution::External`].
///
/// CRATE ROOT (gate-5 MINOR): the canonical Cargo layout roots modules at `src/`,
/// so `crate::a` = `src/a.rs`. At each depth the `src/`-prefixed form and the bare
/// repo-root form are probed as SEPARATE candidate groups: a src-only crate binds
/// `src/a.rs`, a flat-root corpus (no `src/` tree) binds the bare `a.rs`. When BOTH
/// forms exist at the same depth the resolver cannot know the true crate root
/// without a `Cargo.toml` anchor, so it degrades to
/// [`AmbiguityReason::CrateRootAmbiguous`] rather than silently first-winning on
/// `src/` (fail-loud). (Workspace multi-crate `crates/<c>/src/` roots stay an
/// unwalked-target gap — its own unit, DEFERRED.md.)
fn resolve_rust(module_path: &str, project: &Project) -> Resolution {
    let segments: Vec<&str> = module_path.split("::").collect();
    let Some((&"crate", rest)) = segments.split_first() else {
        return Resolution::External;
    };
    // Drop a trailing glob (`crate::api::*`) — it names the module, not a child.
    let rest: Vec<&str> = rest.iter().copied().filter(|s| *s != "*").collect();
    // Longest prefix first: the deepest real module file wins over its parents.
    for take in (1..=rest.len()).rev() {
        let base = rest[..take].join("/");
        let src_hit = [format!("src/{base}.rs"), format!("src/{base}/mod.rs")]
            .into_iter()
            .map(Utf8PathBuf::from)
            .find(|p| project.contains(p));
        let bare_hit = [format!("{base}.rs"), format!("{base}/mod.rs")]
            .into_iter()
            .map(Utf8PathBuf::from)
            .find(|p| project.contains(p));
        match (src_hit, bare_hit) {
            // Both roots hold a module for this base → undecidable crate root.
            (Some(_), Some(_)) => {
                return Resolution::Ambiguous(AmbiguityReason::CrateRootAmbiguous);
            }
            (Some(path), None) | (None, Some(path)) => return Resolution::Resolved(path),
            (None, None) => continue,
        }
    }
    // In-crate path that binds no walked module → broken/unwalked, not external.
    Resolution::Ambiguous(AmbiguityReason::UnwalkedTarget)
}

/// After a [`Resolution::Resolved`], whether `module_path`'s segments extend
/// BEYOND the resolved file — i.e. the file was bound by a PREFIX of the path and
/// the trailing segments name in-file MEMBERS, not the module itself. Rust
/// `use crate::m::E::V` gives `resolve_rust` the specifier `crate::m::E`, which
/// binds `m.rs` consuming only `m`, leaving `E` (a type INSIDE `m.rs`); the
/// imported item `V` is then `E`'s variant — a DEEP sub-path, never a top-level
/// decl of `m.rs`. When this returns true the decl lookup MUST degrade to a
/// file-edge-only bind: looking the bare last segment (`V`) up against the file
/// would fabricate an edge to an unrelated same-named top-level decl (the XH2
/// qualified-path scope-erasure false bind).
///
/// Only Rust's `crate::`-deep paths embed members in the specifier this way.
/// TS/Python/Go specifiers resolve the WHOLE module (the imported item is always
/// a direct top-level member), so they never leave a suffix — return false.
pub fn resolved_leaves_member_suffix(
    lang: Language,
    module_path: &str,
    resolved_file: &Utf8Path,
) -> bool {
    match lang {
        Language::Rust => rust_leaves_member_suffix(module_path, resolved_file),
        Language::TypeScript | Language::Python | Language::Go => false,
    }
}

/// Rust half of [`resolved_leaves_member_suffix`]: true iff the `crate::`-rooted
/// `module_path` has MORE `::` segments than the resolved file's module depth.
/// The file's depth mirrors `resolve_rust`'s own candidate forms (`a/b.rs` and
/// `a/b/mod.rs` both = depth 2), so `rest.len() > depth` is exactly "the resolver
/// consumed a proper prefix, leaving member segments". A non-`crate` root never
/// bound a file here, so it leaves no suffix.
fn rust_leaves_member_suffix(module_path: &str, resolved_file: &Utf8Path) -> bool {
    let segments: Vec<&str> = module_path.split("::").collect();
    let Some((&"crate", rest)) = segments.split_first() else {
        return false;
    };
    let rest_len = rest.iter().filter(|s| **s != "*").count();
    rest_len > rust_file_module_depth(resolved_file)
}

/// Module-path depth of a resolved Rust file: `m.rs`/`m/mod.rs` = 1, `a/b.rs` =
/// 2. Strips the `.rs`/`/mod.rs` suffix `resolve_rust` appended, then counts
/// path components — the inverse of the `base.rs`/`base/mod.rs` candidate join.
fn rust_file_module_depth(file: &Utf8Path) -> usize {
    let s = file.as_str();
    // A Cargo `src/` crate root is not a module segment — strip it so `src/m.rs`
    // reads as depth 1 (matches `crate::m`), mirroring resolve_rust's src-first
    // candidate order. Without this the member-suffix guard would mis-count a
    // src-layout re-export hop (`crate::m::E` → `src/m.rs`) and skip the guard.
    let s = s.strip_prefix("src/").unwrap_or(s);
    let stem = s
        .strip_suffix("/mod.rs")
        .or_else(|| s.strip_suffix(".rs"))
        .unwrap_or(s);
    if stem.is_empty() {
        0
    } else {
        stem.split('/').count()
    }
}

/// TS: apply a tsconfig `paths` alias if one matches, else treat the specifier
/// as relative to `from_file`'s directory; a bare (non-relative, non-alias)
/// specifier is a package import = [`Resolution::External`]. A relative/aliased
/// (in-project) specifier that binds nothing is
/// [`AmbiguityReason::UnwalkedTarget`], never a guessed path. Extension/index
/// candidates are tried in TypeScript's own precedence order.
fn resolve_ts(from_file: &Utf8Path, specifier: &str, project: &Project) -> Resolution {
    if let Some(base) = ts_alias_target(specifier, project) {
        return ts_candidates(&base, project)
            .unwrap_or(Resolution::Ambiguous(AmbiguityReason::UnwalkedTarget));
    }
    if specifier.starts_with("./") || specifier.starts_with("../") {
        let base = join_relative(from_file.parent().unwrap_or(Utf8Path::new("")), specifier);
        return ts_candidates(&base, project)
            .unwrap_or(Resolution::Ambiguous(AmbiguityReason::UnwalkedTarget));
    }
    Resolution::External
}

/// Rewrites `specifier` through the first matching tsconfig alias, returning the
/// baseUrl-relative, normalised target stem (no extension). `None` = no alias.
fn ts_alias_target(specifier: &str, project: &Project) -> Option<Utf8PathBuf> {
    for alias in &project.ts_paths {
        if alias.wildcard {
            if let Some(suffix) = specifier.strip_prefix(&alias.prefix) {
                let repl = alias.replacements.first()?;
                let target = repl.replace('*', suffix);
                return Some(join_relative(&project.ts_base_url, &target));
            }
        } else if specifier == alias.prefix {
            let repl = alias.replacements.first()?;
            return Some(join_relative(&project.ts_base_url, repl));
        }
    }
    None
}

/// TS module-file candidate order for a project-relative stem: exact `.ts`/
/// `.tsx`, then the `index` folder forms.
fn ts_candidates(base: &Utf8Path, project: &Project) -> Option<Resolution> {
    for suffix in [".ts", ".tsx", "/index.ts", "/index.tsx"] {
        let path = Utf8PathBuf::from(format!("{base}{suffix}"));
        if project.contains(&path) {
            return Some(Resolution::Resolved(path));
        }
    }
    None
}

/// Python: a leading-dot relative import binds against `from_file`'s package
/// (one dot = current package, each extra dot = one parent up); an absolute
/// import binds a top-level package. A target directory that exists but lacks
/// `__init__.py` is a namespace package = [`AmbiguityReason::NamespacePackage`];
/// a fully-absent absolute target is [`Resolution::External`].
fn resolve_python(from_file: &Utf8Path, module_path: &str, project: &Project) -> Resolution {
    let dots = module_path.chars().take_while(|c| *c == '.').count();
    let name = &module_path[dots..];
    let name_segs: Vec<&str> = if name.is_empty() {
        Vec::new()
    } else {
        name.split('.').collect()
    };

    let base: Utf8PathBuf = if dots == 0 {
        // Absolute import: resolve from the project root.
        Utf8PathBuf::new()
    } else {
        // Relative: start at the file's package dir, then climb `dots - 1`.
        let mut dir = from_file
            .parent()
            .unwrap_or(Utf8Path::new(""))
            .to_path_buf();
        for _ in 0..dots.saturating_sub(1) {
            dir = dir.parent().unwrap_or(Utf8Path::new("")).to_path_buf();
        }
        dir
    };

    let mut target = base;
    for seg in &name_segs {
        target.push(seg);
    }

    // Module file: `<target>.py`.
    let module_file = Utf8PathBuf::from(format!("{target}.py"));
    if project.contains(&module_file) {
        return Resolution::Resolved(module_file);
    }
    // Package: `<target>/__init__.py`.
    let init = target.join("__init__.py");
    if project.contains(&init) {
        return Resolution::Resolved(init);
    }
    // Directory exists (has walked files under it) but no `__init__.py` → ns pkg.
    if !target.as_str().is_empty() && dir_has_files(&target, project) {
        return Resolution::Ambiguous(AmbiguityReason::NamespacePackage);
    }
    // A relative import (in-package) that binds nothing is broken/unwalked; an
    // absent absolute import is a third-party/std package = External.
    if dots > 0 {
        Resolution::Ambiguous(AmbiguityReason::UnwalkedTarget)
    } else {
        Resolution::External
    }
}

/// Go: strip the `go.mod` module prefix to a package dir under the project and
/// bind its representative (lexicographically-first) `.go` file. A path outside
/// the module with a `vendor/<path>/` twin is [`AmbiguityReason::Vendoring`];
/// otherwise it is an external module = [`Resolution::External`].
fn resolve_go(package_path: &str, project: &Project) -> Resolution {
    if let Some(module) = &project.go_module {
        // Inside the module but with no walked file for the package → unwalked.
        let unwalked = Resolution::Ambiguous(AmbiguityReason::UnwalkedTarget);
        if package_path == module.as_str() {
            return go_representative(Utf8Path::new(""), project).unwrap_or(unwalked);
        }
        if let Some(rel) = package_path.strip_prefix(&format!("{module}/")) {
            return go_representative(Utf8Path::new(rel), project).unwrap_or(unwalked);
        }
    }
    // Outside the module: a vendored twin makes the bound file build-dependent.
    let vendor_dir = Utf8PathBuf::from(format!("vendor/{package_path}"));
    if dir_has_go(&vendor_dir, project) {
        return Resolution::Ambiguous(AmbiguityReason::Vendoring);
    }
    Resolution::External
}

/// The representative in-package file for a Go package dir: its lexicographically
/// first direct `.go` child (packages are dir-level; a single file names them).
fn go_representative(pkg_dir: &Utf8Path, project: &Project) -> Option<Resolution> {
    project
        .files
        .iter()
        .find(|f| f.parent() == Some(pkg_dir) && f.extension() == Some("go"))
        .map(|f| Resolution::Resolved(f.clone()))
}

/// Whether any walked file lives directly under `dir` (used to tell an existing
/// namespace-package directory from an absent module).
fn dir_has_files(dir: &Utf8Path, project: &Project) -> bool {
    project.files.iter().any(|f| f.starts_with(dir))
}

/// Whether any walked `.go` file lives under `dir` (vendor-twin probe).
fn dir_has_go(dir: &Utf8Path, project: &Project) -> bool {
    project
        .files
        .iter()
        .any(|f| f.starts_with(dir) && f.extension() == Some("go"))
}

/// Joins a `./`/`../`-bearing relative specifier onto a base directory,
/// collapsing `.` and `..` without touching the filesystem (paths are corpus-
/// relative, so a `..` that escapes the root simply yields a non-existent stem
/// that no candidate matches).
fn join_relative(base: &Utf8Path, relative: &str) -> Utf8PathBuf {
    let mut parts: Vec<&str> = base
        .as_str()
        .split('/')
        .filter(|s| !s.is_empty() && *s != ".")
        .collect();
    for seg in relative.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                parts.pop();
            }
            other => parts.push(other),
        }
    }
    Utf8PathBuf::from(parts.join("/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn files(paths: &[&str]) -> BTreeSet<Utf8PathBuf> {
        paths.iter().map(Utf8PathBuf::from).collect()
    }

    #[test]
    fn rust_deepest_module_prefix_wins_over_symbol_tail() {
        let p = Project::new(files(&["api.rs", "internal.rs"]));
        assert_eq!(
            resolve(
                Language::Rust,
                Utf8Path::new("facade.rs"),
                "crate::api::helper",
                SiteKind::Static,
                &p
            ),
            Resolution::Resolved(Utf8PathBuf::from("api.rs"))
        );
    }

    /// Gate-5 MINOR: a Cargo `src/` layout roots modules at `src/`, so a pure
    /// src-layout `crate::a` binds `src/a.rs`; a flat-root corpus (no `src/`) binds
    /// the bare form. When BOTH forms exist at the same base the crate root is
    /// undecidable (no `Cargo.toml` anchor) → `Ambiguous(CrateRootAmbiguous)`, never
    /// a silent src-first win. Member-suffix depth strips the `src/` prefix so the
    /// hop guard still fires on a src-layout deep path.
    #[test]
    fn rust_src_layout_prefers_src_over_root_twin() {
        // Pure src-layout (only src/a.rs) binds src/a.rs.
        let src_only = Project::new(files(&["src/a.rs"]));
        assert_eq!(
            resolve(
                Language::Rust,
                Utf8Path::new("src/consumer.rs"),
                "crate::a::X",
                SiteKind::Static,
                &src_only
            ),
            Resolution::Resolved(Utf8PathBuf::from("src/a.rs"))
        );
        // Both a root twin AND the src module exist at the same base → the crate
        // root is undecidable (no Cargo.toml anchor) → Ambiguous, never src-first.
        let p = Project::new(files(&["a.rs", "src/a.rs"]));
        assert_eq!(
            resolve(
                Language::Rust,
                Utf8Path::new("src/consumer.rs"),
                "crate::a::X",
                SiteKind::Static,
                &p
            ),
            Resolution::Ambiguous(AmbiguityReason::CrateRootAmbiguous)
        );
        // Flat-root layout (no src/ tree) still binds the bare form.
        let flat = Project::new(files(&["a.rs"]));
        assert_eq!(
            resolve(
                Language::Rust,
                Utf8Path::new("consumer.rs"),
                "crate::a::X",
                SiteKind::Static,
                &flat
            ),
            Resolution::Resolved(Utf8PathBuf::from("a.rs"))
        );
        // src/ `mod.rs` form resolves too.
        let modp = Project::new(files(&["src/a/mod.rs"]));
        assert_eq!(
            resolve(
                Language::Rust,
                Utf8Path::new("src/consumer.rs"),
                "crate::a",
                SiteKind::Static,
                &modp
            ),
            Resolution::Resolved(Utf8PathBuf::from("src/a/mod.rs"))
        );
        // Member-suffix depth strips `src/`: `crate::m::E` → `src/m.rs` (depth 1),
        // rest ["m","E"] → leftover "E" is a member (guard fires under src-layout).
        assert!(resolved_leaves_member_suffix(
            Language::Rust,
            "crate::m::E",
            Utf8Path::new("src/m.rs")
        ));
    }

    #[test]
    fn member_suffix_flags_deep_rust_path_only() {
        // `crate::m::E` binds `m.rs` (depth 1) with rest ["m","E"] → leftover "E"
        // is an in-file member → the further item is a deep sub-path.
        assert!(resolved_leaves_member_suffix(
            Language::Rust,
            "crate::m::E",
            Utf8Path::new("m.rs")
        ));
        // `crate::m::foo` (rest ["m"], depth 1) binds `m.rs` fully → no suffix.
        assert!(!resolved_leaves_member_suffix(
            Language::Rust,
            "crate::m",
            Utf8Path::new("m.rs")
        ));
        // `mod.rs` form has the same depth as the flat form.
        assert!(resolved_leaves_member_suffix(
            Language::Rust,
            "crate::m::E",
            Utf8Path::new("m/mod.rs")
        ));
        // When `m/E.rs` is a real submodule (depth 2 == rest.len) there is no
        // leftover — the item IS a top-level decl of `E.rs`.
        assert!(!resolved_leaves_member_suffix(
            Language::Rust,
            "crate::m::E",
            Utf8Path::new("m/E.rs")
        ));
        // A trailing glob never counts as a member segment.
        assert!(!resolved_leaves_member_suffix(
            Language::Rust,
            "crate::m::*",
            Utf8Path::new("m.rs")
        ));
        // Non-Rust specifiers resolve the whole module → never a member suffix.
        assert!(!resolved_leaves_member_suffix(
            Language::Python,
            "a.b.c",
            Utf8Path::new("a/b/c.py")
        ));
        assert!(!resolved_leaves_member_suffix(
            Language::TypeScript,
            "./t",
            Utf8Path::new("t.ts")
        ));
    }

    #[test]
    fn rust_glob_names_the_module() {
        let p = Project::new(files(&["api.rs"]));
        assert_eq!(
            resolve(
                Language::Rust,
                Utf8Path::new("consumer.rs"),
                "crate::api::*",
                SiteKind::Static,
                &p
            ),
            Resolution::Resolved(Utf8PathBuf::from("api.rs"))
        );
    }

    #[test]
    fn rust_non_crate_root_is_external() {
        let p = Project::new(files(&["api.rs"]));
        assert_eq!(
            resolve(
                Language::Rust,
                Utf8Path::new("api.rs"),
                "std::fs::File",
                SiteKind::Static,
                &p
            ),
            Resolution::External
        );
    }

    #[test]
    fn ts_tsconfig_alias_then_index() {
        let p = Project::new(files(&["helpers/index.ts", "paths.ts"]))
            .with_tsconfig(r#"{"compilerOptions":{"baseUrl":".","paths":{"@app/*":["./*"]}}}"#)
            .expect("valid tsconfig");
        assert_eq!(
            resolve(
                Language::TypeScript,
                Utf8Path::new("paths.ts"),
                "@app/helpers",
                SiteKind::Static,
                &p
            ),
            Resolution::Resolved(Utf8PathBuf::from("helpers/index.ts"))
        );
    }

    #[test]
    fn ts_bare_specifier_is_external() {
        let p = Project::new(files(&["consumer.ts"]));
        assert_eq!(
            resolve(
                Language::TypeScript,
                Utf8Path::new("consumer.ts"),
                "react",
                SiteKind::Static,
                &p
            ),
            Resolution::External
        );
    }

    #[test]
    fn malformed_tsconfig_is_typed_error_not_silent_skip() {
        let err = Project::new(files(&[])).with_tsconfig("{ not json");
        assert!(matches!(err, Err(ResolveError::Tsconfig(_))));
    }

    #[test]
    fn python_namespace_package_is_ambiguous() {
        let p = Project::new(files(&["ns_consumer.py", "nspkg/mod.py"]));
        assert_eq!(
            resolve(
                Language::Python,
                Utf8Path::new("ns_consumer.py"),
                "nspkg",
                SiteKind::Static,
                &p
            ),
            Resolution::Ambiguous(AmbiguityReason::NamespacePackage)
        );
    }

    #[test]
    fn python_relative_module_binds() {
        let p = Project::new(files(&["api.py", "core.py"]));
        assert_eq!(
            resolve(
                Language::Python,
                Utf8Path::new("api.py"),
                ".core",
                SiteKind::Static,
                &p
            ),
            Resolution::Resolved(Utf8PathBuf::from("core.py"))
        );
    }

    #[test]
    fn go_vendored_twin_is_ambiguous() {
        let p = Project::new(files(&[
            "consumer/consumer.go",
            "vendor/thirdparty.example/lib/lib.go",
        ]))
        .with_go_mod("module example.com/x\n\ngo 1.23\n");
        assert_eq!(
            resolve(
                Language::Go,
                Utf8Path::new("consumer/consumer.go"),
                "thirdparty.example/lib",
                SiteKind::Static,
                &p
            ),
            Resolution::Ambiguous(AmbiguityReason::Vendoring)
        );
    }

    #[test]
    fn go_package_binds_representative_file() {
        let p = Project::new(files(&["api/api.go", "core/core.go"]))
            .with_go_mod("module example.com/x\n");
        assert_eq!(
            resolve(
                Language::Go,
                Utf8Path::new("api/api.go"),
                "example.com/x/core",
                SiteKind::Static,
                &p
            ),
            Resolution::Resolved(Utf8PathBuf::from("core/core.go"))
        );
    }

    #[test]
    fn site_kinds_short_circuit_to_typed_ambiguity() {
        let p = Project::new(files(&["dynamic.rs"]));
        for (site, reason) in [
            (SiteKind::Dynamic, AmbiguityReason::DynamicDispatch),
            (SiteKind::Conditional, AmbiguityReason::ConditionalImport),
            (SiteKind::GoDot, AmbiguityReason::GoDotImport),
        ] {
            assert_eq!(
                resolve(Language::Rust, Utf8Path::new("dynamic.rs"), "", site, &p),
                Resolution::Ambiguous(reason)
            );
        }
    }
}
