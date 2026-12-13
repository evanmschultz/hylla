//! Gate, two checks over the source tree:
//! - `std::env::var`/`var_os`/`vars`/`vars_os` reads are banned outside
//!   `hylla-config`, the SOLE env/config reader (`docs/constitution/crates.md`).
//! - Every environment-variable NAME the tree declares still parses under
//!   `hylla_config::EnvVarName::parse`; see [`check_declared_names`]. It lives here, not in
//!   `hylla-config`'s tests, because a change in any crate can break it.
//!
//! A textual scan, not a `syn`-based AST walk (no new deps; agents may not
//! `cargo add` — orchestrator-only) — good enough for a merge-gate lint:
//! doc-comment lines (`///`, `//!`, `//`) are skipped entirely (so a
//! docstring merely *mentioning* `std::env::var` never trips it, see
//! `hylla-fe-api/src/bin/devserver.rs`'s `resolve_addr` doc), and a
//! brace-depth tracker skips anything nested under a `#[cfg(test)]` item —
//! tests are allowed to read real env vars directly (e.g. `HYLLA_TEST_OLLAMA`
//! opt-in gates), per the exemption list below.
//!
//! Exemptions (all five apply independently):
//! 1. `crates/hylla-config/**` — the one legitimate reader.
//! 2. Any file under a `tests/` directory (integration test binaries).
//! 3. Any line nested inside a `#[cfg(test)]`-attributed item/module,
//!    inline or out-of-line: a file every declaration loading it (by name or
//!    by `#[path]`) gates on `#[cfg(test)]`, directly or through its parent.
//! 4. `env::args`/`env::args_os` (process argv, not an env var read) is
//!    never flagged — only `var`/`var_os`/`vars`/`vars_os`.
//! 5. `app/src-tauri/src/modules/**` — the vendored terminal shell's OWN
//!    terminal-emulation modules (pty/shell_init, lsp/env, workspace,
//!    history, agent). WHY: `app/` is a hard-fork excluded from the cargo
//!    workspace (`docs/constitution/crates.md`); those modules read SHELL/PATH/ZDOTDIR/
//!    HISTFILE/APPDIR/etc. to EMULATE a terminal — a terminal's own env
//!    conventions, not hylla config. The HYLLA integration edge
//!    (`app/src-tauri/src/hylla.rs`, `lib.rs`) stays GUARDED: it must
//!    still route env through `hylla-config`.
//!
//! `xtask` itself is exempt by construction: [`scan_roots`] only walks
//! `crates/*/src` and the Tauri shells' `src`, never `xtask/`.

use std::collections::{HashMap, HashSet};
use std::path::{Component, Path, PathBuf};

use anyhow::{Context, Result};

/// One offending `env::var*`/`env::vars*` call site found outside the
/// allowed reader.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Violation {
    pub file: PathBuf,
    pub line: usize,
    pub text: String,
}

/// The banned call-site substrings. Matching on `env::var(` (rather than
/// requiring the `std::` prefix) also catches the common `use std::env;`
/// + bare `env::var(...)` call-site style used across the workspace.
const BANNED_SUBSTRINGS: &[&str] = &["env::var(", "env::var_os(", "env::vars(", "env::vars_os("];

/// Runs the gate: both checks, each printing what it found, and `Err` (failing the `ci` step)
/// if either found something.
pub fn check(workspace_root: &Path) -> Result<()> {
    let reads = check_reads(workspace_root);
    let names = check_declared_names(workspace_root);
    reads.and(names)
}

/// The read ban: scans the workspace, prints every violation, and returns `Err` if any were
/// found.
fn check_reads(workspace_root: &Path) -> Result<()> {
    let violations = scan(workspace_root)?;
    if violations.is_empty() {
        println!("env-guard: no std::env::var/vars reads outside hylla-config");
        return Ok(());
    }
    eprintln!(
        "\x1b[31menv-guard: {} disallowed std::env::var/vars read(s) outside hylla-config:\x1b[0m",
        violations.len()
    );
    for v in &violations {
        eprintln!("  {}:{}: {}", v.file.display(), v.line, v.text.trim());
    }
    anyhow::bail!(
        "std::env is read outside hylla-config: route these through \
         hylla_config::Cascade instead, or move the call into a #[cfg(test)]/tests/ block"
    );
}

/// Scans the workspace and returns every violation found (empty = clean).
/// Exposed separately from [`check`] so the xtask self-test (plant a
/// violation, assert it's caught, remove it) can assert on the returned
/// list instead of parsing stdout.
pub fn scan(workspace_root: &Path) -> Result<Vec<Violation>> {
    let report = scan_report(workspace_root)?;
    for note in &report.notes {
        eprintln!("{note}");
    }
    Ok(report.violations)
}

/// What one scan found: the violations, and one line per module declaration
/// the guard could not resolve (each exempts nothing).
struct ScanReport {
    violations: Vec<Violation>,
    notes: Vec<String>,
}

fn scan_report(workspace_root: &Path) -> Result<ScanReport> {
    let mut report = ScanReport {
        violations: Vec::new(),
        notes: Vec::new(),
    };
    for root in scan_roots(workspace_root) {
        if !root.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        collect_rs_files(&root, &mut files)?;
        let graph = module_graph(&root, &files)?;
        let mut memo = HashMap::new();
        for file in &files {
            if is_exempt_path(file)
                || is_cfg_test_module_file(file, &graph, &mut memo, &mut HashSet::new())
            {
                continue;
            }
            report.violations.extend(scan_file(file)?);
        }
        report.notes.extend(graph.notes);
    }
    Ok(report)
}

/// The directories the gate scans: every crate's `src/` plus both Tauri
/// shells' `src/` (they also must route through `hylla-config`).
/// `xtask/` and build scripts outside `src/` are never walked at all.
pub(crate) fn scan_roots(workspace_root: &Path) -> Vec<PathBuf> {
    let mut roots = Vec::new();
    let crates_dir = workspace_root.join("crates");
    if let Ok(entries) = std::fs::read_dir(&crates_dir) {
        for entry in entries.flatten() {
            let src = entry.path().join("src");
            if src.is_dir() {
                roots.push(src);
            }
        }
    }
    for (manifest, _) in crate::ci_job::TAURI_MANIFESTS {
        let src = workspace_root.join(manifest).with_file_name("src");
        if src.is_dir() {
            roots.push(src);
        }
    }
    roots
}

/// Recursively collects every `.rs` file under `dir`.
pub(crate) fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) -> Result<()> {
    for entry in std::fs::read_dir(dir).with_context(|| format!("read_dir {}", dir.display()))? {
        let entry = entry?;
        let path = entry.path();
        let file_type = entry.file_type()?;
        if file_type.is_dir() {
            collect_rs_files(&path, out)?;
        } else if file_type.is_file() && path.extension().is_some_and(|ext| ext == "rs") {
            out.push(path);
        }
    }
    Ok(())
}

/// Exemption (1) `hylla-config/**`, (2) any `tests/` directory, and (5)
/// the vendored shell's own `app/src-tauri/src/modules/**` terminal-emulation
/// modules — checked on the path itself, not the file contents. The
/// `src-tauri`-anchored `modules` segment keeps the exemption from leaking
/// to any crate that happens to name a dir `modules`, and leaves the HYLLA
/// integration edge (`app/src-tauri/src/hylla.rs`, `lib.rs`) guarded.
fn is_exempt_path(path: &Path) -> bool {
    let components: Vec<_> = path
        .components()
        .filter_map(|c| c.as_os_str().to_str())
        .collect();
    if components.contains(&"hylla-config") || components.contains(&"tests") {
        return true;
    }
    // (5) `.../src-tauri/.../modules/...`: vendored shell modules only.
    let tauri = components.iter().position(|&c| c == "src-tauri");
    let modules = components.iter().position(|&c| c == "modules");
    matches!((tauri, modules), (Some(t), Some(m)) if m > t)
}

/// Exemption (3) for the out-of-line form: `path` is exempt only when EVERY
/// declaration seen loading it is `#[cfg(test)]`-gated or sits in a file that
/// is itself exempt. Decided by the declarations, never the file's name, so
/// one ungated load anywhere keeps the file guarded. A file nothing is seen
/// loading (a crate root, or one only an unresolved declaration loads) stays
/// guarded.
fn is_cfg_test_module_file(
    path: &Path,
    graph: &ModuleGraph,
    memo: &mut HashMap<PathBuf, bool>,
    visiting: &mut HashSet<PathBuf>,
) -> bool {
    let key = normalize(path);
    if let Some(&known) = memo.get(&key) {
        return known;
    }
    // A load cycle cannot prove a test-only load, so it stays guarded.
    if !visiting.insert(key.clone()) {
        return false;
    }
    let exempt = graph.loads.get(&key).is_some_and(|loads| {
        !loads.is_empty()
            && loads
                .iter()
                .all(|l| l.gated || is_cfg_test_module_file(&l.from, graph, memo, visiting))
    });
    visiting.remove(&key);
    memo.insert(key, exempt);
    exempt
}

/// One declaration that loads a file.
struct Load {
    from: PathBuf,
    gated: bool,
}

/// Every load of every file in one scan root, keyed by the normalized
/// loaded path, plus one note per declaration the guard could not resolve.
#[derive(Default)]
struct ModuleGraph {
    loads: HashMap<PathBuf, Vec<Load>>,
    notes: Vec<String>,
}

impl ModuleGraph {
    fn add(&mut self, target: &Path, from: &Path, gated: bool) {
        self.loads.entry(normalize(target)).or_default().push(Load {
            from: from.to_path_buf(),
            gated,
        });
    }
}

/// Builds the load graph of one scan root. Resolution follows the Rust
/// Reference (Items › Modules › "Module source filenames" and "The `path`
/// attribute", via Context7 `/rust-lang/reference`):
/// - a top-level `#[path]` is relative to the declaring file's directory,
///   for mod-rs and non-mod-rs files alike;
/// - a plain `mod x;` in a mod-rs file (`mod.rs`, `lib.rs`, `main.rs`, a
///   `src/bin/*.rs` root) loads `<dir>/x.rs` or `<dir>/x/mod.rs`; in any other
///   file `f.rs` it loads from `<dir>/f/`;
/// - a file loaded through `#[path]` resolves its own children from its own
///   directory, like a mod-rs file, and `mod r#x;` loads `x.rs` (both
///   probed with rustc).
///
/// A declaration inside an inline module block, one only the token scan saw,
/// or a `#[path]` whose value is not a plain or raw string, is not resolved.
/// An ungated one counts as an ungated load of every file it could name
/// (every file in the root, when the value is unreadable), so it can only
/// guard more; a gated one exempts nothing. Each gets a note, except an
/// ungated plain inline `mod x;` the parse read, which could never have
/// exempted anything.
fn module_graph(src_root: &Path, files: &[PathBuf]) -> Result<ModuleGraph> {
    let mut parsed = Vec::with_capacity(files.len());
    let mut path_loaded = HashSet::new();
    for file in files {
        let decls = module_decls(file)?;
        let dir = file.parent().unwrap_or(Path::new(""));
        for d in &decls {
            if let (ModPath::Resolved(rel), true) = (&d.path, d.top_level) {
                path_loaded.insert(normalize(&dir.join(rel)));
            }
        }
        parsed.push((file, decls));
    }

    let mut graph = ModuleGraph::default();
    for (file, decls) in parsed {
        let dir = file.parent().unwrap_or(Path::new(""));
        for d in decls {
            match (&d.path, d.top_level) {
                (ModPath::Resolved(rel), true) => graph.add(&dir.join(rel), file, d.gated),
                (ModPath::None, true) => {
                    for base in child_dirs(src_root, file, &path_loaded) {
                        graph.add(&base.join(format!("{}.rs", d.name)), file, d.gated);
                        graph.add(&base.join(&d.name).join("mod.rs"), file, d.gated);
                    }
                }
                (path, _) => {
                    if !d.gated {
                        let file_name = match path {
                            ModPath::Resolved(rel) => Path::new(rel)
                                .file_name()
                                .and_then(|n| n.to_str())
                                .map(str::to_owned),
                            ModPath::None => Some(format!("{}.rs", d.name)),
                            ModPath::Unresolved(_) => None,
                        };
                        for f in files {
                            if loadable_as(f, file_name.as_deref(), &d.name, path) {
                                graph.add(f, file, false);
                            }
                        }
                    }
                    if d.gated || !d.parsed || !matches!(path, ModPath::None) {
                        graph.notes.push(format!(
                            "env-guard: cannot resolve `{}` at {}:{}; it exempts nothing, \
                             so the file it loads stays guarded",
                            d.text,
                            file.display(),
                            d.line
                        ));
                    }
                }
            }
        }
    }
    Ok(graph)
}

/// Whether an unresolved declaration could load `f`: by the file name a
/// `#[path]` names, by module name for a plain `mod x;`, and, when the
/// `#[path]` value cannot be read at all, any file.
fn loadable_as(f: &Path, file_name: Option<&str>, name: &str, path: &ModPath) -> bool {
    match path {
        ModPath::None => {
            f.file_name().and_then(|n| n.to_str()) == file_name
                || (f.file_name().is_some_and(|n| n == "mod.rs")
                    && f.parent()
                        .and_then(|p| p.file_name())
                        .is_some_and(|n| n == name))
        }
        _ => file_name.is_none_or(|want| f.file_name().is_some_and(|n| n == want)),
    }
}

/// The directories a plain `mod x;` in `file` resolves from.
fn child_dirs(src_root: &Path, file: &Path, path_loaded: &HashSet<PathBuf>) -> Vec<PathBuf> {
    let dir = file.parent().unwrap_or(Path::new(""));
    let Some(stem) = file.file_stem() else {
        return vec![dir.to_path_buf()];
    };
    let mod_rs = matches!(stem.to_str(), Some("mod" | "lib" | "main"))
        || normalize(dir) == normalize(&src_root.join("bin"));
    let mut out = Vec::new();
    if mod_rs || path_loaded.contains(&normalize(file)) {
        out.push(dir.to_path_buf());
    }
    if !mod_rs {
        out.push(dir.join(stem));
    }
    out
}

/// Lexically folds `.` and `..`, so a declared `../x.rs` and the walked
/// path compare equal without touching the filesystem.
fn normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for c in path.components() {
        match c {
            Component::CurDir => {}
            Component::ParentDir => {
                if !out.pop() {
                    out.push(c);
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// One out-of-line `mod <name>;` declaration line and its attribute run.
struct ModDecl {
    /// The name with any `r#` removed: the file-system name.
    name: String,
    /// `#[cfg(test)]` sits in the attribute run directly above it.
    gated: bool,
    /// The `#[path]` in that run, if any.
    path: ModPath,
    /// The declaration line starts at column zero (not in an inline block).
    top_level: bool,
    /// The parse read it; `false` = only the token scan saw it.
    parsed: bool,
    /// 1-based line and the declaration as written, for notes.
    line: usize,
    text: String,
}

/// A declaration's `#[path]` attribute.
#[derive(Default)]
enum ModPath {
    #[default]
    None,
    Resolved(String),
    /// Present, but its value is not a plain or raw string literal.
    Unresolved(String),
}

/// The attribute run directly above a declaration.
#[derive(Default)]
struct AttrRun {
    gated: bool,
    path: ModPath,
}

impl AttrRun {
    /// Records one whole attribute, `#[…]`, possibly joined from lines.
    fn add(&mut self, attr: &str) {
        let Some(inner) = attr_inner(attr) else {
            if attr.contains("path") {
                self.path = ModPath::Unresolved(attr.to_owned());
            }
            return;
        };
        if inner.split_whitespace().collect::<String>() == "cfg(test)" {
            self.gated = true;
        }
        if let Some(rest) = inner.strip_prefix("path")
            && !rest.starts_with(is_ident_char)
        {
            self.path = match path_value(rest) {
                Some(v) => ModPath::Resolved(v.to_owned()),
                None => ModPath::Unresolved(attr.to_owned()),
            };
        } else if tokens(&strip_code(inner, &mut Lex::Code)).contains(&"path") {
            // `cfg_attr(…, path = …)` and the like: a file the guard cannot name.
            self.path = ModPath::Unresolved(attr.to_owned());
        }
    }
}

/// `# [ inner ]` → `inner`.
fn attr_inner(attr: &str) -> Option<&str> {
    let rest = attr.strip_prefix('#')?.trim_start().strip_prefix('[')?;
    Some(rest.trim_end().strip_suffix(']')?.trim())
}

/// ` = "x.rs"` or ` = r#"x.rs"#` → `x.rs`; anything else (an escape, a
/// macro, a trailing token) is `None`.
fn path_value(rest: &str) -> Option<&str> {
    let lit = rest.trim_start().strip_prefix('=')?.trim();
    if let Some(body) = lit.strip_prefix('"') {
        let (v, tail) = body.split_once('"')?;
        return (!v.contains('\\') && tail.is_empty()).then_some(v);
    }
    let raw = lit.strip_prefix('r')?;
    let hashes = raw.len() - raw.trim_start_matches('#').len();
    let body = raw[hashes..].strip_prefix('"')?;
    let close = format!("\"{}", "#".repeat(hashes));
    let (v, tail) = body.split_once(close.as_str())?;
    tail.is_empty().then_some(v)
}

/// The index of the `]` that brings `depth` to zero, scanning stripped code
/// from `from`; else the depth still open at the end of the line.
fn attr_end(code: &[char], from: usize, mut depth: i32) -> Result<usize, i32> {
    for (i, &c) in code.iter().enumerate().skip(from) {
        match c {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth <= 0 {
                    return Ok(i);
                }
            }
            _ => {}
        }
    }
    Err(depth)
}

/// Every out-of-line `mod <name>;` declaration in `file`. Attributes are split
/// off on stripped code, so a bracket inside a string never moves them, and
/// several attributes plus the declaration may share one line. Afterwards a
/// token scan finds every `mod <name>;` the parse did not; each becomes an
/// ungated, unparsed declaration, so a parse that misses one guards more,
/// never less. When the file names a `path =` anywhere, such a declaration
/// could load any file.
fn module_decls(file: &Path) -> Result<Vec<ModDecl>> {
    let content =
        std::fs::read_to_string(file).with_context(|| format!("read {}", file.display()))?;
    let mut lex = Lex::Code;
    let mut run = AttrRun::default();
    let mut open: Option<(String, i32)> = None;
    let mut out = Vec::new();
    let mut toks: Vec<(usize, String)> = Vec::new();
    for (idx, line) in content.lines().enumerate() {
        let starts_in_code = matches!(lex, Lex::Code);
        let stripped = strip_code(line, &mut lex);
        toks.extend(
            tokens(&stripped)
                .into_iter()
                .map(|t| (idx + 1, t.to_owned())),
        );
        if !starts_in_code && open.is_none() {
            run = AttrRun::default();
            continue;
        }
        let raw: Vec<char> = line.chars().collect();
        let code: Vec<char> = stripped.chars().collect();
        let text = |from: usize, to: usize| raw[from..to].iter().collect::<String>();
        let mut pos = 0;
        if let Some((mut attr, depth)) = open.take() {
            match attr_end(&code, 0, depth) {
                Ok(end) => {
                    attr.push(' ');
                    attr.push_str(text(0, end + 1).trim());
                    run.add(&attr);
                    pos = end + 1;
                }
                Err(depth) => {
                    attr.push(' ');
                    attr.push_str(line.trim());
                    open = Some((attr, depth));
                    continue;
                }
            }
        }
        loop {
            while code.get(pos).is_some_and(|c| c.is_whitespace()) {
                pos += 1;
            }
            let opens_attr = code.get(pos) == Some(&'#')
                && code[pos + 1..].iter().find(|c| !c.is_whitespace()) == Some(&'[');
            if !opens_attr {
                break;
            }
            match attr_end(&code, pos + 1, 0) {
                Ok(end) => {
                    run.add(&text(pos, end + 1));
                    pos = end + 1;
                }
                Err(depth) => {
                    open = Some((text(pos, raw.len()), depth));
                    break;
                }
            }
        }
        let rest: String = code[pos..].iter().collect();
        let rest = rest.trim();
        if open.is_some() || rest.is_empty() {
            continue;
        }
        if let Some(name) = declared_module_name(rest) {
            let run = std::mem::take(&mut run);
            out.push(ModDecl {
                name: name.to_owned(),
                gated: run.gated,
                text: match &run.path {
                    ModPath::None => rest.to_owned(),
                    ModPath::Resolved(v) => format!("#[path = \"{v}\"] {rest}"),
                    ModPath::Unresolved(attr) => format!("{attr} {rest}"),
                },
                path: run.path,
                top_level: !line.starts_with(char::is_whitespace),
                parsed: true,
                line: idx + 1,
            });
        }
        run = AttrRun::default();
    }

    let names_a_path = toks
        .windows(3)
        .any(|w| matches!(w[0].1.as_str(), "[" | "(" | ",") && w[1].1 == "path" && w[2].1 == "=");
    let parsed: HashSet<(usize, String)> = out.iter().map(|d| (d.line, d.name.clone())).collect();
    let lines: Vec<&str> = content.lines().collect();
    for w in toks.windows(3) {
        let name = w[1].1.strip_prefix("r#").unwrap_or(&w[1].1);
        if w[0].1 != "mod" || w[2].1 != ";" || !name.starts_with(is_ident_char) {
            continue;
        }
        if parsed.contains(&(w[0].0, name.to_owned())) {
            continue;
        }
        let text = lines[w[0].0 - 1].trim().to_owned();
        out.push(ModDecl {
            name: name.to_owned(),
            gated: false,
            path: if names_a_path {
                ModPath::Unresolved(text.clone())
            } else {
                ModPath::None
            },
            top_level: false,
            parsed: false,
            line: w[0].0,
            text,
        });
    }
    // `include!` (any delimiter) and a macro-built `mod $x;` load files the
    // guard cannot name, so each is an ungated load of any file — unless its
    // whole line sits inside a `#[cfg(test)]` block, where it is compiled
    // only into tests and so is a gated load that exempts nothing.
    let test_lines: HashSet<usize> = classify_lines(&content)
        .into_iter()
        .filter(|l| l.test_at_end)
        .map(|l| l.line)
        .collect();
    for (i, (line, tok)) in toks.iter().enumerate() {
        let next = |k: usize| toks.get(i + k).map(|t| t.1.as_str());
        let any_file =
            (tok == "include" && next(1) == Some("!")) || (tok == "mod" && next(1) == Some("$"));
        if any_file {
            let text = lines[line - 1].trim().to_owned();
            out.push(ModDecl {
                name: String::new(),
                gated: test_lines.contains(line),
                path: ModPath::Unresolved(text.clone()),
                top_level: false,
                parsed: false,
                line: *line,
                text,
            });
        }
    }
    Ok(out)
}

/// `[pub[(…)]] mod [r#]<name>;` → `name`.
fn declared_module_name(line: &str) -> Option<&str> {
    let rest = match line.strip_prefix("pub") {
        Some(rest) => {
            let rest = rest.trim_start();
            match rest.strip_prefix('(') {
                Some(vis) => vis.split_once(')')?.1.trim_start(),
                None => rest,
            }
        }
        None => line,
    };
    let name = rest.strip_prefix("mod ")?.strip_suffix(';')?.trim();
    let name = name.strip_prefix("r#").unwrap_or(name);
    (!name.is_empty() && name.chars().all(is_ident_char)).then_some(name)
}

/// Lexer carry-state for the brace-depth tracker: the token context the
/// scanner is inside AT A LINE BOUNDARY. Only `{`/`}` seen in [`Lex::Code`]
/// move nesting depth — braces inside string/char literals and comments are
/// inert. Without this, a stray `let s = "{";` (or a `/* } */`) inside a
/// `#[cfg(test)]` module net-imbalanced the counter and leaked the test
/// exemption past the module's real closing brace, hiding a later PROD
/// `std::env::var`.
#[derive(Clone, Copy)]
enum Lex {
    /// Ordinary code — braces count, literals/comments open here.
    Code,
    /// Inside a normal/byte string (`"…"`); may span lines via `\`-EOL.
    Str,
    /// Inside a raw string (`r#"…"#`); payload = the `#` hash width.
    RawStr(usize),
    /// Inside a block comment (`/* … */`); payload = nest depth (they nest).
    Block(u32),
}

/// An identifier char — used to keep `for`/`error` from being mistaken for a
/// `r`/`b` string prefix.
fn is_ident_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

/// Does a raw-string closer (`hashes` `#`) sit at `chars[at..]`?
fn raw_close_matches(chars: &[char], at: usize, hashes: usize) -> bool {
    (0..hashes).all(|k| chars.get(at + k) == Some(&'#'))
}

/// Try to open a string at `i`: normal `"`, byte `b"`, raw `r#"…`, or
/// byte-raw `br#"…`. Returns the new carry + consumed char count, else `None`.
fn try_open_string(chars: &[char], i: usize) -> Option<(Lex, usize)> {
    let mut k = i;
    if chars.get(k) == Some(&'b') {
        k += 1;
    }
    if chars.get(k) == Some(&'r') {
        // raw string: `r` then `#`* then `"`; a non-`"` tail = not a string.
        let mut h = k + 1;
        let mut hashes = 0;
        while chars.get(h) == Some(&'#') {
            hashes += 1;
            h += 1;
        }
        return (chars.get(h) == Some(&'"')).then_some((Lex::RawStr(hashes), h + 1 - i));
    }
    if chars.get(k) == Some(&'"') {
        return Some((Lex::Str, k + 1 - i));
    }
    None
}

/// If a char literal starts at `i` (`chars[i] == '\''`), return the index
/// just past its closing quote; `None` = a lifetime tick, not a literal. A
/// literal may itself contain `{`/`}` (`'{'`, `'\u{7F}'`) — those must not
/// count toward depth.
fn char_literal_end(chars: &[char], i: usize) -> Option<usize> {
    if chars.get(i + 1) == Some(&'\\') {
        // Escaped: '\n', '\'', '\u{7F}', …
        let mut k = i + 2;
        if chars.get(k) == Some(&'u') {
            while k < chars.len() && chars[k] != '}' {
                k += 1;
            }
            if k < chars.len() {
                k += 1; // past `}`
            }
        } else {
            k += 1; // past the single escaped char
        }
        return (chars.get(k) == Some(&'\'')).then_some(k + 1);
    }
    // Simple `'x'` (x may be `{`/`}`); anything else at i+2 = a lifetime.
    (chars.get(i + 2) == Some(&'\'')).then_some(i + 3)
}

/// Scans one file for banned `env::var*`/`env::vars*` call sites over the
/// [`code_lines`] projection (which already applies exemptions (2)/(3)), and
/// never flags (4) `env::args`/`env::args_os` — `args` matches no `var`/`vars`
/// pattern, so BANNED_SUBSTRINGS satisfies (4) by itself.
fn scan_file(path: &Path) -> Result<Vec<Violation>> {
    Ok(code_lines(path)?
        .into_iter()
        .filter(|(_, line)| BANNED_SUBSTRINGS.iter().any(|pat| line.contains(pat)))
        .map(|(line_no, text)| Violation {
            file: path.to_path_buf(),
            line: line_no,
            text,
        })
        .collect())
}

/// One file's PRODUCTION code lines as `(1-based line number, raw line)`:
/// comment lines, attribute lines, blank lines, string/block-comment
/// continuation lines, and everything nested under a `#[cfg(test)]` item are
/// dropped. Shared substrate so a second static guard (`timeout-guard`) reuses
/// ONE lexer rather than drifting from a copy of it.
pub(crate) fn code_lines(path: &Path) -> Result<Vec<(usize, String)>> {
    let content =
        std::fs::read_to_string(path).with_context(|| format!("read {}", path.display()))?;
    Ok(classify_lines(&content)
        .into_iter()
        .filter(|l| !l.test_at_start)
        .map(|l| (l.line, l.text.to_owned()))
        .collect())
}

/// One code line of a file and where it sits against `#[cfg(test)]` scopes.
struct CodeLine<'a> {
    /// 1-based line number.
    line: usize,
    text: &'a str,
    /// The line starts inside a `#[cfg(test)]` item's block.
    test_at_start: bool,
    /// That block is still open when the line ends, so nothing on the line
    /// sits outside it.
    test_at_end: bool,
}

/// The lines [`code_lines`] considers, each with its `#[cfg(test)]` scope.
fn classify_lines(content: &str) -> Vec<CodeLine<'_>> {
    let mut out = Vec::new();
    // `depth` = current `{`/`}` nesting depth. `test_scope_depth` = Some(d)
    // once a `#[cfg(test)]`-attributed item opened its block at depth `d`
    // (i.e. reached depth `d + 1`); every line while `depth > d` is exempt.
    // Cleared once `depth` falls back to `d`. `lex` carries string/comment
    // context across line boundaries so literal braces never move `depth`.
    let mut depth: i32 = 0;
    let mut test_scope_depth: Option<i32> = None;
    let mut pending_cfg_test = false;
    let mut lex = Lex::Code;

    for (idx, line) in content.lines().enumerate() {
        // Line/violation heuristics apply ONLY when the line begins in code —
        // a continuation line of a multi-line string or block comment is not
        // scanned for `#[cfg(test)]` or banned reads, but its braces are still
        // consumed (inertly) by the lexer below so `lex`/`depth` stay correct.
        let line_starts_in_code = matches!(lex, Lex::Code);
        let mut kept = None;
        if line_starts_in_code {
            let trimmed = line.trim_start();

            // (3a) A whole-line `//` comment contributes nothing.
            if trimmed.starts_with("//") {
                continue;
            }

            if trimmed.starts_with("#[cfg(test)]") {
                pending_cfg_test = true;
            } else if !trimmed.starts_with('#') && !trimmed.is_empty() {
                kept = Some(test_scope_depth.is_some_and(|d| depth > d));
            }
        }

        // Adjust brace depth ONLY for code-context `{`/`}`, and latch a
        // pending cfg(test) onto the depth at which its block opens.
        for c in strip_code(line, &mut lex).chars() {
            match c {
                '{' => {
                    if pending_cfg_test && test_scope_depth.is_none() {
                        test_scope_depth = Some(depth);
                        pending_cfg_test = false;
                    }
                    depth += 1;
                }
                '}' => {
                    depth -= 1;
                    if let Some(d) = test_scope_depth
                        && depth <= d
                    {
                        test_scope_depth = None;
                    }
                }
                _ => {}
            }
        }
        if let Some(test_at_start) = kept {
            out.push(CodeLine {
                line: idx + 1,
                text: line,
                test_at_start,
                test_at_end: test_at_start && test_scope_depth.is_some_and(|d| depth > d),
            });
        }
    }

    out
}

/// `line` with every string, char-literal and comment character blanked to a
/// space, so char positions still match the raw line; `lex` carries the
/// context the line ends in over to the next one.
fn strip_code(line: &str, lex: &mut Lex) -> String {
    strip_except_literal(line, lex, &[])
}

fn strip_except_literal(line: &str, lex: &mut Lex, literal: &[char]) -> String {
    let chars: Vec<char> = line.chars().collect();
    let n = chars.len();
    let mut out = vec![' '; n];
    let mut i = 0;
    while i < n {
        match *lex {
            Lex::Block(nest) => {
                if chars[i] == '*' && i + 1 < n && chars[i + 1] == '/' {
                    *lex = if nest <= 1 {
                        Lex::Code
                    } else {
                        Lex::Block(nest - 1)
                    };
                    i += 2;
                } else if chars[i] == '/' && i + 1 < n && chars[i + 1] == '*' {
                    *lex = Lex::Block(nest + 1);
                    i += 2;
                } else {
                    i += 1;
                }
            }
            Lex::Str => {
                if chars[i] == '\\' {
                    i += 2; // skip the escaped char (incl. an escaped `"`)
                } else {
                    if chars[i] == '"' {
                        *lex = Lex::Code;
                    }
                    i += 1;
                }
            }
            Lex::RawStr(hashes) => {
                if chars[i] == '"' && raw_close_matches(&chars, i + 1, hashes) {
                    *lex = Lex::Code;
                    i += 1 + hashes;
                } else {
                    i += 1;
                }
            }
            Lex::Code => {
                let c = chars[i];
                if c == '/' && i + 1 < n && chars[i + 1] == '/' {
                    break; // rest of the line is a comment
                }
                if c == '/' && i + 1 < n && chars[i + 1] == '*' {
                    *lex = Lex::Block(1);
                    i += 2;
                    continue;
                }
                // String open — guard against a trailing identifier char
                // so `for`/`error`/`sub` don't misfire as `r`/`b` prefixes.
                let prefix_ok = i == 0 || !is_ident_char(chars[i - 1]);
                if !literal.is_empty() && chars[i..].starts_with(literal) {
                    out[i..i + literal.len()].copy_from_slice(literal);
                    i += literal.len();
                    continue;
                }
                if prefix_ok && let Some((new_lex, consumed)) = try_open_string(&chars, i) {
                    *lex = new_lex;
                    i += consumed;
                    continue;
                }
                if c == '\''
                    && let Some(next) = char_literal_end(&chars, i)
                {
                    i = next; // char literal — its braces are inert
                    continue;
                }
                out[i] = c;
                i += 1;
            }
        }
    }
    out.into_iter().collect()
}

/// Code including one quoted argument of interest; other literals and comments are blank.
pub(crate) fn rust_code_with_literal(content: &str, literal: &str) -> String {
    let mut lex = Lex::Code;
    let literal: Vec<_> = literal.chars().collect();
    content
        .lines()
        .map(|line| strip_except_literal(line, &mut lex, &literal))
        .collect::<Vec<_>>()
        .join("\n")
}

/// The identifiers (a raw `r#x` kept whole) and single punctuation characters
/// of a [`strip_code`] line.
pub(crate) fn tokens(code: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut it = code.char_indices().peekable();
    while let Some((start, c)) = it.next() {
        if c.is_whitespace() {
            continue;
        }
        let mut end = start + c.len_utf8();
        if is_ident_char(c) {
            while let Some(&(i, n)) = it.peek() {
                let raw_ident =
                    &code[start..i] == "r" && n == '#' && code[i + 1..].starts_with(is_ident_char);
                if !(is_ident_char(n) || raw_ident) {
                    break;
                }
                end = i + n.len_utf8();
                it.next();
            }
        }
        out.push(&code[start..end]);
    }
    out
}

/// Call shapes that declare an environment-variable NAME, each a literal prefix of the quoted
/// NAME it declares.
const DECLARATION_MARKERS: [&str; 5] = [
    ".env(",
    ".env_remove(",
    "env::var(",
    "env::var_os(",
    "key_env_var",
];

/// Source roots that declare NAMEs. `app/src-tauri` is outside the Cargo workspace yet declares
/// the git and shell variables the desktop shell spawns with.
const DECLARATION_ROOTS: [&str; 3] = ["crates", "xtask", "app/src-tauri/src"];

/// The fewest canonical NAMEs a real tree declares. A walk that finds fewer has gone blind, and a
/// blind walk reports green.
const MIN_CANONICAL_NAMES: usize = 25;

/// The declaration label every scanned NAME is parsed under.
const DECLARED_BY: &str = "claude_code";

/// The name check. `EnvVarName::parse` may only say no to pasted credentials, so a NAME this
/// tree declares must still parse: a refusal would be an outage. It ranges over the declaration
/// sites, not a hand-kept list that drifts from them.
///
/// Scope: a syntax recogniser over [`DECLARATION_MARKERS`] in `.rs` files under
/// [`DECLARATION_ROOTS`], test code included. A NAME built by `format!`, held in a constant,
/// reached through a helper or declared into settings.db at run time is invisible to it. Listed
/// [`hylla_config::RESERVED_ENV_NAMES`] and NAMEs outside `[A-Z_][A-Z0-9_]*` (Windows'
/// `ProgramFiles` among them) are not graded: the parser refuses both by design.
pub fn check_declared_names(workspace_root: &Path) -> Result<()> {
    let mut declared = std::collections::BTreeMap::new();
    let mut files = 0;
    for relative in DECLARATION_ROOTS {
        let mut per_root = std::collections::BTreeMap::new();
        let mut per_root_files = 0;
        let dir = workspace_root.join(relative);
        if dir.is_dir() {
            scan_declarations(&dir, &mut per_root, &mut per_root_files)?;
        }
        if per_root_files == 0 || per_root.is_empty() {
            anyhow::bail!(
                "env-guard: {relative} yielded {} names over {per_root_files} files; \
                 a scan that finds nothing reports a false green",
                per_root.len()
            );
        }
        for (name, at) in per_root {
            declared.entry(name).or_insert(at);
        }
        files += per_root_files;
    }

    let canonical: Vec<(&String, &String)> = declared
        .iter()
        .filter(|(name, _)| is_graded(name))
        .collect();
    if canonical.len() < MIN_CANONICAL_NAMES {
        anyhow::bail!(
            "env-guard: {} canonical names over {files} files is below the {MIN_CANONICAL_NAMES} \
             this tree is known to declare",
            canonical.len()
        );
    }

    let refused: Vec<_> = canonical
        .into_iter()
        .filter(|(name, _)| hylla_config::EnvVarName::parse(DECLARED_BY, (*name).clone()).is_err())
        .collect();
    if refused.is_empty() {
        println!(
            "env-guard: every declared env name parses ({} names over {files} files)",
            declared.len()
        );
        return Ok(());
    }
    let list: String = refused
        .iter()
        .map(|(name, at)| format!("\n  {at}: {name}"))
        .collect();
    anyhow::bail!(
        "env-guard: {} declared env name(s) refused by hylla_config::EnvVarName::parse; rename \
         each, or change the rule in hylla-config if the name is right:{list}",
        refused.len()
    );
}

/// A NAME the parser is meant to accept: not a listed reserved name, and in `[A-Z_][A-Z0-9_]*`.
fn is_graded(name: &str) -> bool {
    !hylla_config::RESERVED_ENV_NAMES
        .iter()
        .any(|(n, _)| *n == name)
        && name.starts_with(|c: char| c.is_ascii_uppercase() || c == '_')
        && name
            .bytes()
            .all(|b| b.is_ascii_uppercase() || b.is_ascii_digit() || b == b'_')
}

/// Every `.rs` file under `dir`, `target` folders skipped: each quoted NAME at a declaration
/// site, with the first `path:line` that declares it.
fn scan_declarations(
    dir: &Path,
    found: &mut std::collections::BTreeMap<String, String>,
    files: &mut usize,
) -> Result<()> {
    for entry in std::fs::read_dir(dir).with_context(|| format!("read_dir {}", dir.display()))? {
        let path = entry?.path();
        if path.is_dir() {
            if path.file_name().is_some_and(|n| n == "target") {
                continue;
            }
            scan_declarations(&path, found, files)?;
        } else if path.extension().is_some_and(|e| e == "rs") {
            *files += 1;
            let src = std::fs::read_to_string(&path)
                .with_context(|| format!("read {}", path.display()))?;
            for (name, line) in declared_names(&src) {
                found
                    .entry(name)
                    .or_insert_with(|| format!("{}:{line}", path.display()));
            }
        }
    }
    Ok(())
}

/// The quoted NAMEs in `src` at a declaration site, each with its 1-based line. A marker counts
/// when, past spaces, tabs, `(`, `:` and `=`, a `"` opens on the same line; the NAME runs to
/// the next `"` or line end.
fn declared_names(src: &str) -> Vec<(String, usize)> {
    let mut out = Vec::new();
    for marker in DECLARATION_MARKERS {
        for (at, _) in src.match_indices(marker) {
            let mut rest = src[at + marker.len()..].chars();
            let opened = rest
                .by_ref()
                .find(|c| !matches!(c, ' ' | '(' | ':' | '=' | '\t'))
                .is_some_and(|c| c == '"');
            if !opened {
                continue;
            }
            let name: String = rest.take_while(|c| *c != '"' && *c != '\n').collect();
            out.push((name, src[..at].matches('\n').count() + 1));
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;

    /// Both Tauri shells are workspace-excluded, so this walk is the only thing that reads them.
    #[test]
    fn the_walk_reaches_every_workspace_excluded_shell() {
        let root = crate::workspace_root().unwrap();
        let roots = scan_roots(&root);
        for (m, _) in crate::ci_job::TAURI_MANIFESTS {
            let want = root.join(m).with_file_name("src");
            assert!(want.is_dir(), "{m}");
            assert!(roots.contains(&want), "{m}: {roots:?}");
        }
    }

    /// A plain, non-test, non-exempt `std::env::var` read is flagged.
    #[test]
    fn flags_a_bare_std_env_var_read_in_production_code() {
        let dir = tempfile::tempdir().unwrap();
        let crates = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(&crates).unwrap();
        write_file(
            &crates.join("lib.rs"),
            "pub fn oops() -> String {\n    std::env::var(\"HYLLA_FOO\").unwrap()\n}\n",
        );

        let violations = scan(dir.path()).unwrap();
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 2);
    }

    /// The same read inside `#[cfg(test)] mod tests { ... }` is exempt.
    #[test]
    fn does_not_flag_env_var_inside_a_cfg_test_module() {
        let dir = tempfile::tempdir().unwrap();
        let crates = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(&crates).unwrap();
        write_file(
            &crates.join("lib.rs"),
            "pub fn real() {}\n\n#[cfg(test)]\nmod tests {\n    #[test]\n    fn t() {\n        let _ = std::env::var(\"HYLLA_TEST_X\");\n    }\n}\n",
        );

        assert!(scan(dir.path()).unwrap().is_empty());
    }

    /// A read after the `#[cfg(test)]` module has closed (back at module
    /// depth 0) is NOT exempt — the scanner must close the exemption when
    /// the block's closing brace is reached, not leak it for the rest of
    /// the file.
    #[test]
    fn flags_env_var_appearing_after_a_closed_cfg_test_module() {
        let dir = tempfile::tempdir().unwrap();
        let crates = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(&crates).unwrap();
        write_file(
            &crates.join("lib.rs"),
            "#[cfg(test)]\nmod tests {\n    fn t() {\n        let _ = std::env::var(\"X\");\n    }\n}\n\npub fn oops() -> String {\n    std::env::var(\"Y\").unwrap()\n}\n",
        );

        let violations = scan(dir.path()).unwrap();
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 9);
    }

    /// Files under `crates/hylla-config/src/**` are exempt regardless of
    /// content — it is the sole legitimate reader.
    #[test]
    fn does_not_flag_hylla_config_crate() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("crates").join("hylla-config").join("src");
        std::fs::create_dir_all(&src).unwrap();
        write_file(
            &src.join("lib.rs"),
            "pub fn real() -> String { std::env::var(\"HYLLA_DATA_DIR\").unwrap() }\n",
        );

        assert!(scan(dir.path()).unwrap().is_empty());
    }

    /// Files under any crate's `tests/` directory are exempt.
    #[test]
    fn does_not_flag_a_tests_directory() {
        let dir = tempfile::tempdir().unwrap();
        let tests_dir = dir.path().join("crates").join("hylla-fake").join("tests");
        std::fs::create_dir_all(&tests_dir).unwrap();
        write_file(
            &tests_dir.join("it.rs"),
            "#[test]\nfn t() { let _ = std::env::var(\"X\"); }\n",
        );

        assert!(scan(dir.path()).unwrap().is_empty());
    }

    /// `env::args`/`env::args_os` (process argv, not an env var) is never
    /// flagged, even outside hylla-config.
    #[test]
    fn does_not_flag_env_args() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(&src).unwrap();
        write_file(
            &src.join("main.rs"),
            "fn main() { let _ = std::env::args(); }\n",
        );

        assert!(scan(dir.path()).unwrap().is_empty());
    }

    /// A doc comment merely mentioning `std::env::var` in prose (e.g.
    /// explaining why a call site does NOT use it directly) is not flagged.
    #[test]
    fn does_not_flag_a_doc_comment_mentioning_env_var() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(&src).unwrap();
        write_file(
            &src.join("lib.rs"),
            "/// Never a direct `std::env::var` call per the sole-env-reader rule.\npub fn real() {}\n",
        );

        assert!(scan(dir.path()).unwrap().is_empty());
    }

    /// `check()` on a clean tree (no crates/app dirs present at all) is
    /// `Ok`.
    #[test]
    fn check_is_ok_on_a_tree_with_nothing_to_scan() {
        let dir = tempfile::tempdir().unwrap();
        check_reads(dir.path()).unwrap();
    }

    /// `check()` returns `Err` when a violation is present — the load-
    /// bearing "gate bites" proof at the unit level (the plant/remove
    /// demonstration on the real tree is done separately, out of band).
    #[test]
    fn check_errs_when_a_violation_is_present() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(&src).unwrap();
        write_file(
            &src.join("lib.rs"),
            "fn oops() { let _ = std::env::var(\"X\"); }\n",
        );

        assert!(check(dir.path()).is_err());
    }

    /// The falsifier's exact repro: a net-imbalanced literal `{` in a string
    /// inside `#[cfg(test)]` must NOT leak the exemption — the PROD
    /// `std::env::var` after the module still flags. (Old brace counter
    /// counted the string's `{`, offset depth, and hid the read.)
    #[test]
    fn flags_prod_env_var_after_cfg_test_module_with_string_literal_brace() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(&src).unwrap();
        write_file(
            &src.join("lib.rs"),
            "#[cfg(test)]\nmod tests {\n    fn t() {\n        let s = \"{\";\n        let _ = s;\n    }\n}\n\npub fn oops() -> String {\n    std::env::var(\"Y\").unwrap()\n}\n",
        );

        let violations = scan(dir.path()).unwrap();
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 10);
    }

    /// Balanced literal braces in a cfg(test) string are a control: the scope
    /// closes normally and the prod read after it flags exactly once.
    #[test]
    fn balanced_string_braces_in_cfg_test_close_scope_normally() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(&src).unwrap();
        write_file(
            &src.join("lib.rs"),
            "#[cfg(test)]\nmod tests {\n    fn t() {\n        let s = \"{}\";\n        let _ = s;\n    }\n}\n\npub fn oops() -> String {\n    std::env::var(\"Y\").unwrap()\n}\n",
        );

        let violations = scan(dir.path()).unwrap();
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 10);
    }

    /// A raw string carrying an unbalanced `{` inside cfg(test) also must not
    /// leak the exemption — raw-string braces are inert to the depth counter.
    #[test]
    fn flags_prod_env_var_after_cfg_test_with_raw_string_brace() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(&src).unwrap();
        write_file(
            &src.join("lib.rs"),
            "#[cfg(test)]\nmod tests {\n    fn t() {\n        let s = r#\"{ leak\"#;\n        let _ = s;\n    }\n}\n\npub fn oops() -> String {\n    std::env::var(\"Y\").unwrap()\n}\n",
        );

        let violations = scan(dir.path()).unwrap();
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 10);
    }

    /// A char literal holding a brace (`'{'`) inside cfg(test) is likewise
    /// inert to the depth counter.
    #[test]
    fn flags_prod_env_var_after_cfg_test_with_char_literal_brace() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(&src).unwrap();
        write_file(
            &src.join("lib.rs"),
            "#[cfg(test)]\nmod tests {\n    fn t() {\n        let c = '{';\n        let _ = c;\n    }\n}\n\npub fn oops() -> String {\n    std::env::var(\"Y\").unwrap()\n}\n",
        );

        let violations = scan(dir.path()).unwrap();
        assert_eq!(violations.len(), 1);
        assert_eq!(violations[0].line, 10);
    }

    /// Exemption (5), both directions: a read under the vendored shell's
    /// `app/src-tauri/src/modules/**` is exempt, but the HYLLA integration
    /// edge (`app/src-tauri/src/hylla.rs`) is NOT — it must still route env
    /// through hylla-config — and `crates/*/src` stays guarded.
    #[test]
    fn vendored_modules_exempt_but_hylla_edge_and_crates_still_guarded() {
        let dir = tempfile::tempdir().unwrap();
        let modules = dir
            .path()
            .join("app")
            .join("src-tauri")
            .join("src")
            .join("modules")
            .join("pty");
        std::fs::create_dir_all(&modules).unwrap();
        write_file(
            &modules.join("shell_init.rs"),
            "pub fn shell() { let _ = std::env::var(\"SHELL\"); }\n",
        );
        // HYLLA integration edge — sibling of modules/, MUST stay guarded.
        let edge = dir.path().join("app").join("src-tauri").join("src");
        write_file(
            &edge.join("hylla.rs"),
            "pub fn cfg() { let _ = std::env::var(\"HYLLA_DATA_DIR\"); }\n",
        );
        // Ordinary crate src — MUST stay guarded.
        let crate_src = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(&crate_src).unwrap();
        write_file(
            &crate_src.join("lib.rs"),
            "pub fn oops() { let _ = std::env::var(\"X\"); }\n",
        );

        let violations = scan(dir.path()).unwrap();
        // modules read exempt; hylla.rs + crate read both flagged.
        assert_eq!(violations.len(), 2);
        let files: Vec<_> = violations
            .iter()
            .map(|v| v.file.file_name().unwrap().to_str().unwrap())
            .collect();
        assert!(files.contains(&"hylla.rs"));
        assert!(files.contains(&"lib.rs"));
        assert!(!files.contains(&"shell_init.rs"));
    }

    /// Exemption (3) holds for an out-of-line `#[cfg(test)] mod tests;` file
    /// under both parent layouts (`foo.rs` + `foo/tests.rs`, `foo/mod.rs` +
    /// `foo/tests.rs`), and the module tree below it.
    #[test]
    fn does_not_flag_an_out_of_line_cfg_test_module_file() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(src.join("apns").join("tests")).unwrap();
        std::fs::create_dir_all(src.join("notices")).unwrap();
        let read = "pub fn t() { let _ = std::env::var_os(\"X\"); }\n";
        write_file(&src.join("lib.rs"), "pub mod apns;\npub mod notices;\n");
        write_file(
            &src.join("apns.rs"),
            "pub fn real() {}\n\n#[cfg(test)]\nmod tests;\n",
        );
        write_file(
            &src.join("apns").join("tests.rs"),
            &format!("mod helpers;\n{read}"),
        );
        write_file(&src.join("apns").join("tests").join("helpers.rs"), read);
        write_file(
            &src.join("notices").join("mod.rs"),
            "#[cfg(test)]\n#[allow(dead_code)]\npub(crate) mod tests;\n",
        );
        write_file(&src.join("notices").join("tests.rs"), read);

        assert_eq!(scan(dir.path()).unwrap(), vec![]);
    }

    /// The out-of-line exemption follows the parent's DECLARATION, never the
    /// file name: a plain `mod tests;`, a sibling of a cfg(test) one, and a
    /// file no parent declares are all still guarded.
    #[test]
    fn flags_an_out_of_line_module_its_parent_does_not_gate_on_cfg_test() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(src.join("a")).unwrap();
        std::fs::create_dir_all(src.join("b")).unwrap();
        std::fs::create_dir_all(src.join("c")).unwrap();
        let read = "pub fn t() { let _ = std::env::var(\"X\"); }\n";
        write_file(&src.join("lib.rs"), "mod a;\nmod b;\nmod c;\n");
        write_file(&src.join("a.rs"), "#[allow(dead_code)]\nmod tests;\n");
        write_file(&src.join("a").join("tests.rs"), read);
        write_file(&src.join("b.rs"), "#[cfg(test)]\nmod tests;\nmod prod;\n");
        write_file(&src.join("b").join("tests.rs"), "");
        write_file(&src.join("b").join("prod.rs"), read);
        write_file(&src.join("c.rs"), "#[cfg(test)]\nmod other;\n");
        write_file(&src.join("c").join("tests.rs"), read);

        let mut flagged: Vec<_> = scan(dir.path())
            .unwrap()
            .into_iter()
            .map(|v| v.file.strip_prefix(&src).unwrap().to_path_buf())
            .collect();
        flagged.sort();
        let want: Vec<PathBuf> = ["a/tests.rs", "b/prod.rs", "c/tests.rs"]
            .iter()
            .map(PathBuf::from)
            .collect();
        assert_eq!(flagged, want);
    }

    /// A `#[cfg(test)] #[path = "…"] mod tests;` exempts the file the path
    /// names, resolved from the declaring file's directory — including from
    /// a non-mod-rs parent and through `..`.
    #[test]
    fn does_not_flag_a_cfg_test_module_loaded_through_a_path_attribute() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(src.join("deep")).unwrap();
        std::fs::create_dir_all(src.join("shared")).unwrap();
        let read = "pub fn t() { let _ = std::env::var_os(\"X\"); }\n";
        write_file(&src.join("lib.rs"), "pub mod board_sync;\npub mod deep;\n");
        write_file(
            &src.join("board_sync.rs"),
            "pub fn real() {}\n\n#[cfg(test)]\n#[path = \"board_sync_tests.rs\"]\nmod tests;\n",
        );
        write_file(&src.join("board_sync_tests.rs"), read);
        write_file(
            &src.join("deep").join("mod.rs"),
            "#[cfg(test)]\n#[path = \"../shared/fixture.rs\"]\npub(crate) mod fixture;\n",
        );
        write_file(&src.join("shared").join("fixture.rs"), read);

        assert_eq!(scan(dir.path()).unwrap(), vec![]);
    }

    /// The `#[path]` mapping never widens the exemption: the same file loaded
    /// without `#[cfg(test)]` is guarded, and a cfg(test) `#[path]` naming
    /// another file leaves the same-named `<dir>/tests.rs` guarded.
    #[test]
    fn flags_a_path_attribute_module_that_is_not_cfg_test_or_points_elsewhere() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(src.join("other")).unwrap();
        let read = "pub fn t() { let _ = std::env::var(\"X\"); }\n";
        write_file(&src.join("lib.rs"), "pub mod board_sync;\npub mod other;\n");
        write_file(
            &src.join("board_sync.rs"),
            "#[path = \"board_sync_tests.rs\"]\nmod tests;\n",
        );
        write_file(&src.join("board_sync_tests.rs"), read);
        write_file(
            &src.join("other.rs"),
            "#[cfg(test)]\n#[path = \"elsewhere.rs\"]\nmod tests;\n",
        );
        write_file(&src.join("other").join("tests.rs"), read);
        write_file(&src.join("elsewhere.rs"), "");

        let mut flagged: Vec<_> = scan(dir.path())
            .unwrap()
            .into_iter()
            .map(|v| v.file.strip_prefix(&src).unwrap().to_path_buf())
            .collect();
        flagged.sort();
        let want: Vec<PathBuf> = ["board_sync_tests.rs", "other/tests.rs"]
            .iter()
            .map(PathBuf::from)
            .collect();
        assert_eq!(flagged, want);
    }

    /// A file loaded both by a cfg(test) `#[path]` and by a plain ungated
    /// `mod <name>;` is compiled into production, so it stays guarded.
    #[test]
    fn flags_a_file_a_cfg_test_path_and_an_ungated_mod_both_load() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(&src).unwrap();
        write_file(&src.join("lib.rs"), "pub mod a;\npub mod bar;\n");
        write_file(
            &src.join("a.rs"),
            "#[cfg(test)]\n#[path = \"bar.rs\"]\nmod t;\n",
        );
        write_file(
            &src.join("bar.rs"),
            "pub fn t() { let _ = std::env::var(\"X\"); }\n",
        );

        let violations = scan(dir.path()).unwrap();
        assert_eq!(violations.len(), 1, "{violations:?}");
        assert!(violations[0].file.ends_with("bar.rs"));
    }

    /// A raw-string `#[path]`, a spaced `#[ path = … ]`, a multi-line
    /// attribute and a raw-identifier module name all resolve, so their
    /// cfg(test) files are exempt and nothing is noted.
    #[test]
    fn resolves_raw_string_spaced_multiline_and_raw_ident_spellings() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(&src).unwrap();
        let read = "pub fn t() { let _ = std::env::var(\"X\"); }\n";
        write_file(
            &src.join("lib.rs"),
            "#[cfg(test)]\n#[path = r\"raw.rs\"]\nmod a;\n\
             #[cfg(test)]\n#[path = r#\"hashed.rs\"#]\nmod b;\n\
             # [ cfg( test ) ]\n#[ path = \"spaced.rs\" ]\nmod c;\n\
             #[cfg(test)]\n#[path =\n    \"multi.rs\"]\nmod d;\n\
             #[cfg(test)]\nmod r#type;\n",
        );
        for f in ["raw.rs", "hashed.rs", "spaced.rs", "multi.rs", "type.rs"] {
            write_file(&src.join(f), read);
        }

        let report = scan_report(dir.path()).unwrap();
        assert_eq!(report.violations, vec![]);
        assert_eq!(report.notes, Vec::<String>::new());
    }

    /// An ungated raw-identifier `mod r#type;` loads `type.rs` too, so a
    /// cfg(test) `#[path]` to the same file does not exempt it.
    #[test]
    fn flags_a_file_an_ungated_raw_identifier_mod_also_loads() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(&src).unwrap();
        write_file(
            &src.join("lib.rs"),
            "pub mod r#type;\n#[cfg(test)]\n#[path = \"type.rs\"]\nmod t;\n",
        );
        write_file(
            &src.join("type.rs"),
            "pub fn t() { let _ = std::env::var(\"X\"); }\n",
        );

        assert_eq!(scan(dir.path()).unwrap().len(), 1);
    }

    /// A `#[path]` inside an inline module block, and one whose value is a
    /// macro, are not resolved: the file stays guarded and one note names
    /// each declaration.
    #[test]
    fn notes_and_guards_path_spellings_it_cannot_resolve() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(&src).unwrap();
        let read = "pub fn t() { let _ = std::env::var(\"X\"); }\n";
        write_file(
            &src.join("lib.rs"),
            "mod inline {\n    #[cfg(test)]\n    #[path = \"inner.rs\"]\n    mod inner;\n}\n\
             #[cfg(test)]\n#[path = concat!(\"mac\", \".rs\")]\nmod m;\n",
        );
        write_file(&src.join("inner.rs"), read);
        write_file(&src.join("mac.rs"), read);

        let report = scan_report(dir.path()).unwrap();
        let mut flagged: Vec<_> = report
            .violations
            .iter()
            .map(|v| v.file.file_name().unwrap().to_str().unwrap().to_owned())
            .collect();
        flagged.sort();
        assert_eq!(flagged, ["inner.rs", "mac.rs"]);
        assert_eq!(report.notes.len(), 2, "{:?}", report.notes);
        assert!(report.notes[0].contains("lib.rs:4"), "{}", report.notes[0]);
        assert!(report.notes[0].contains("inner.rs"), "{}", report.notes[0]);
        assert!(report.notes[1].contains("lib.rs:8"), "{}", report.notes[1]);
        assert!(report.notes[1].contains("concat!"), "{}", report.notes[1]);
    }

    /// An ungated `#[path]` inside an inline block can only guard more: it
    /// counts as a production load of every file with the name it gives.
    #[test]
    fn an_ungated_inline_path_guards_a_same_named_cfg_test_file() {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("crates").join("hylla-fake").join("src");
        std::fs::create_dir_all(src.join("inline")).unwrap();
        write_file(
            &src.join("lib.rs"),
            "mod inline {\n    #[path = \"x.rs\"]\n    mod inner;\n}\n#[cfg(test)]\nmod x;\n",
        );
        write_file(
            &src.join("x.rs"),
            "pub fn t() { let _ = std::env::var(\"X\"); }\n",
        );
        write_file(&src.join("inline").join("x.rs"), "");

        let report = scan_report(dir.path()).unwrap();
        assert_eq!(report.violations.len(), 1, "{:?}", report.violations);
        assert_eq!(report.notes.len(), 1, "{:?}", report.notes);
    }

    const READ: &str = "pub fn t() { let _ = std::env::var(\"X\"); }\n";
    const GATED_PATH_TO_BAR: (&str, &str) =
        ("a.rs", "#[cfg(test)]\n#[path = \"bar.rs\"]\nmod t;\n");

    /// A workspace whose one crate `src/` holds `files`.
    fn probe_tree(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let src = dir.path().join("crates").join("hylla-fake").join("src");
        for (rel, body) in files {
            let path = src.join(rel);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            write_file(&path, body);
        }
        dir
    }

    fn flagged_names(report: &ScanReport) -> Vec<String> {
        let mut names: Vec<_> = report
            .violations
            .iter()
            .map(|v| v.file.file_name().unwrap().to_str().unwrap().to_owned())
            .collect();
        names.sort();
        names
    }

    /// P1: attributes and a declaration on one line are split, so the ungated
    /// `pub mod bar;` is read and keeps `bar.rs` guarded with no note.
    #[test]
    fn reads_a_declaration_sharing_a_line_with_its_attribute() {
        let dir = probe_tree(&[
            ("lib.rs", "pub mod a;\n#[allow(unused)] pub mod bar;\n"),
            GATED_PATH_TO_BAR,
            ("bar.rs", READ),
        ]);
        let report = scan_report(dir.path()).unwrap();
        assert_eq!(flagged_names(&report), ["bar.rs"]);
        assert_eq!(report.notes, Vec::<String>::new());
    }

    /// P2: a `[` inside a string in an attribute does not open a bracket, so
    /// the next line's `pub mod bar;` is read, not swallowed.
    #[test]
    fn a_bracket_in_an_attribute_string_does_not_swallow_the_next_line() {
        let dir = probe_tree(&[
            ("lib.rs", "pub mod a;\n#[doc = \"[\"]\npub mod bar;\n"),
            GATED_PATH_TO_BAR,
            ("bar.rs", READ),
        ]);
        let report = scan_report(dir.path()).unwrap();
        assert_eq!(flagged_names(&report), ["bar.rs"]);
        assert_eq!(report.notes, Vec::<String>::new());
    }

    /// P3: one-line `#[cfg(test)] #[path] mod t;` resolves and exempts its
    /// file; the ungated one-line form beside it keeps its file guarded.
    #[test]
    fn resolves_one_line_path_declarations() {
        let dir = probe_tree(&[
            (
                "lib.rs",
                "#[cfg(test)] #[path = \"x.rs\"] mod t;\n\
                 #[allow(dead_code)] #[path = \"y.rs\"] mod u;\n",
            ),
            ("x.rs", READ),
            ("y.rs", READ),
        ]);
        let report = scan_report(dir.path()).unwrap();
        assert_eq!(flagged_names(&report), ["y.rs"]);
        assert_eq!(report.notes, Vec::<String>::new());
    }

    /// A `mod <name>;` the parse cannot read (two on a line, one split over
    /// lines) is still an ungated load by name, with one note each.
    #[test]
    fn the_token_scan_guards_declarations_the_parse_misses() {
        for (lib, notes) in [
            ("pub mod a; pub mod bar;\n", vec!["lib.rs:1", "lib.rs:1"]),
            ("pub mod a;\npub mod\nbar;\n", vec!["lib.rs:2"]),
        ] {
            let dir = probe_tree(&[("lib.rs", lib), GATED_PATH_TO_BAR, ("bar.rs", READ)]);
            let report = scan_report(dir.path()).unwrap();
            assert_eq!(flagged_names(&report), ["bar.rs"], "{lib}");
            assert_eq!(report.notes.len(), notes.len(), "{lib}: {:?}", report.notes);
            for (note, at) in report.notes.iter().zip(notes) {
                assert!(note.contains(at), "{note}");
            }
        }
    }

    /// `include!(…)` and a macro-built `mod $x;` load a file the guard cannot
    /// name: every file stays guarded, with one note naming the site.
    #[test]
    fn include_and_macro_built_mod_guard_any_file() {
        for (lib, at) in [
            (
                "pub mod a;\ninclude!(concat!(\"bar\", \".rs\"));\n",
                "lib.rs:2",
            ),
            (
                "pub mod a;\ninclude!{concat!(\"bar\", \".rs\")}\n",
                "lib.rs:2",
            ),
            (
                "pub mod a;\ninclude![concat!(\"bar\", \".rs\")];\n",
                "lib.rs:2",
            ),
            (
                "pub mod a;\nmacro_rules! m { ($n:ident) => { mod $n; } }\nm!(bar);\n",
                "lib.rs:2",
            ),
        ] {
            let dir = probe_tree(&[("lib.rs", lib), GATED_PATH_TO_BAR, ("bar.rs", READ)]);
            let report = scan_report(dir.path()).unwrap();
            assert_eq!(flagged_names(&report), ["bar.rs"], "{lib}");
            assert_eq!(report.notes.len(), 1, "{lib}: {:?}", report.notes);
            assert!(report.notes[0].contains(at), "{}", report.notes[0]);
        }
    }

    /// An `include!` inside a `#[cfg(test)]` block is compiled only into
    /// tests: it leaves a cfg(test) file exempt, notes the site, and a real
    /// production read beside it is still flagged.
    #[test]
    fn an_include_inside_a_cfg_test_block_keeps_cfg_test_files_exempt() {
        let dir = probe_tree(&[
            (
                "lib.rs",
                "pub mod a;\npub mod prod;\n#[cfg(test)]\nmod tests {\n    mod m {\n        include!(\"m.rs\");\n    }\n}\n",
            ),
            GATED_PATH_TO_BAR,
            ("bar.rs", READ),
            ("prod.rs", READ),
        ]);
        let report = scan_report(dir.path()).unwrap();
        assert_eq!(flagged_names(&report), ["prod.rs"]);
        assert_eq!(report.notes.len(), 1, "{:?}", report.notes);
        assert!(report.notes[0].contains("lib.rs:6"), "{}", report.notes[0]);
    }

    /// An `include!` on the line that closes a `#[cfg(test)]` block sits
    /// outside it, so it still guards any file.
    #[test]
    fn an_include_after_a_cfg_test_block_closes_still_guards_any_file() {
        let dir = probe_tree(&[
            (
                "lib.rs",
                "pub mod a;\n#[cfg(test)]\nmod tests {\n    fn t() {}\n} include!(\"m.rs\");\n",
            ),
            GATED_PATH_TO_BAR,
            ("bar.rs", READ),
        ]);
        let report = scan_report(dir.path()).unwrap();
        assert_eq!(flagged_names(&report), ["bar.rs"]);
    }

    /// The new guard flags every line `main`'s guard flags, on every probe
    /// where it cannot be sure a load is test-only.
    #[test]
    fn flags_a_superset_of_mains_guard_on_every_probe() {
        let probes: &[&[(&str, &str)]] = &[
            &[
                ("lib.rs", "pub mod a;\n#[allow(unused)] pub mod bar;\n"),
                GATED_PATH_TO_BAR,
            ],
            &[
                ("lib.rs", "pub mod a;\n#[doc = \"[\"]\npub mod bar;\n"),
                GATED_PATH_TO_BAR,
            ],
            &[
                (
                    "lib.rs",
                    "pub mod a;\n#[allow(dead_code)] #[path = \"bar.rs\"] mod u;\n",
                ),
                GATED_PATH_TO_BAR,
            ],
            &[("lib.rs", "pub mod a; pub mod bar;\n"), GATED_PATH_TO_BAR],
            &[("lib.rs", "pub mod a;\npub mod\nbar;\n"), GATED_PATH_TO_BAR],
            &[("lib.rs", "pub mod a;\npub mod bar;\n"), GATED_PATH_TO_BAR],
            &[
                (
                    "lib.rs",
                    "pub mod a;\n#[cfg_attr(all(), path = \"bar.rs\")]\nmod other;\n",
                ),
                GATED_PATH_TO_BAR,
            ],
            &[(
                "lib.rs",
                "const S: &str = \"\n#[cfg(test)]\nmod bar;\n\";\n",
            )],
            &[
                ("lib.rs", "#[cfg(test)]\nmod bar;\nmod a;\n"),
                ("a.rs", "#[cfg(test)]\nmod tests;\nmod bar;\n"),
                ("a/tests.rs", READ),
            ],
            &[
                (
                    "lib.rs",
                    "pub mod a;\ninclude!(concat!(\"bar\", \".rs\"));\n",
                ),
                GATED_PATH_TO_BAR,
            ],
            &[
                (
                    "lib.rs",
                    "pub mod a;\ninclude!{concat!(\"bar\", \".rs\")}\n",
                ),
                GATED_PATH_TO_BAR,
            ],
            &[
                (
                    "lib.rs",
                    "pub mod a;\ninclude![concat!(\"bar\", \".rs\")];\n",
                ),
                GATED_PATH_TO_BAR,
            ],
            &[
                (
                    "lib.rs",
                    "pub mod a;\nmacro_rules! m { ($n:ident) => { mod $n; } }\nm!(bar);\n",
                ),
                GATED_PATH_TO_BAR,
            ],
        ];
        for files in probes {
            let mut files = files.to_vec();
            files.push(("bar.rs", READ));
            files.push(("a/bar.rs", READ));
            let dir = probe_tree(&files);
            let new: HashSet<_> = scan(dir.path())
                .unwrap()
                .into_iter()
                .map(|v| (v.file, v.line))
                .collect();
            let mut main_flags = Vec::new();
            for root in scan_roots(dir.path()) {
                let mut walked = Vec::new();
                collect_rs_files(&root, &mut walked).unwrap();
                for f in walked {
                    if !is_exempt_path(&f) && !main_guard::exempt(&f) {
                        main_flags.extend(scan_file(&f).unwrap());
                    }
                }
            }
            assert!(!main_flags.is_empty(), "{files:?}");
            for v in main_flags {
                assert!(
                    new.contains(&(v.file.clone(), v.line)),
                    "{files:?}: main flags {v:?}, the new guard does not"
                );
            }
        }
    }

    /// `main`'s out-of-line exemption, kept as the reference the new guard
    /// must never guard less than.
    mod main_guard {
        use std::path::{Path, PathBuf};

        pub fn exempt(path: &Path) -> bool {
            let Some((name, dir)) = name_and_dir(path) else {
                return false;
            };
            for parent in parents(dir) {
                if !parent.is_file() {
                    continue;
                }
                let decls = declarations(&parent, name);
                if !decls.is_empty() && decls.iter().all(|&g| g) {
                    return true;
                }
                if !decls.is_empty() {
                    return exempt(&parent);
                }
            }
            false
        }

        fn name_and_dir(path: &Path) -> Option<(&str, &Path)> {
            let stem = path.file_stem()?.to_str()?;
            let dir = path.parent()?;
            match stem {
                "lib" | "main" => None,
                "mod" => Some((dir.file_name()?.to_str()?, dir.parent()?)),
                _ => Some((stem, dir)),
            }
        }

        fn parents(dir: &Path) -> Vec<PathBuf> {
            let mut out = vec![dir.join("mod.rs"), dir.join("lib.rs"), dir.join("main.rs")];
            if let (Some(up), Some(name)) = (dir.parent(), dir.file_name()) {
                let mut sibling = name.to_os_string();
                sibling.push(".rs");
                out.push(up.join(sibling));
            }
            out
        }

        fn declarations(parent: &Path, name: &str) -> Vec<bool> {
            let content = std::fs::read_to_string(parent).unwrap();
            let decl = format!("mod {name};");
            let mut gated = false;
            let mut out = Vec::new();
            for line in content.lines() {
                let t = line.trim();
                if t.is_empty() || t.starts_with("//") {
                    continue;
                }
                if t.starts_with("#[") {
                    gated |= t == "#[cfg(test)]";
                    continue;
                }
                let is_decl = t == decl
                    || t.strip_prefix("pub").is_some_and(|rest| {
                        let rest = rest.trim_start();
                        let rest = match rest.strip_prefix('(') {
                            Some(vis) => vis.split_once(')').map_or("", |(_, r)| r).trim_start(),
                            None => rest,
                        };
                        rest == decl
                    });
                if is_decl {
                    out.push(gated);
                }
                gated = false;
            }
            out
        }
    }

    /// The declaration recogniser, one case per call shape. Fixtures escape their quotes so this
    /// file's own scan never reads them as declarations.
    #[test]
    fn declared_names_reads_each_declaration_shape() {
        type Found = &'static [(&'static str, usize)];
        let cases: &[(&str, &str, Found)] = &[
            ("a command env", "c.env(\"APP_A\", v);\n", &[("APP_A", 1)]),
            (
                "env_remove with spaces",
                "c.env_remove(  \"B_B\");\n",
                &[("B_B", 1)],
            ),
            (
                "a var_os read on line two",
                "\nstd::env::var_os(\"C\")\n",
                &[("C", 2)],
            ),
            (
                "a key_env_var setting",
                "key_env_var = \"D_KEY\"\n",
                &[("D_KEY", 1)],
            ),
            (
                "a key_env_var field holding no literal",
                "key_env_var: Some(x)\n",
                &[],
            ),
            ("a NAME held in a variable", "c.env(name, v);\n", &[]),
            (
                "a quote left open at line end",
                "c.env(\"E\n\");\n",
                &[("E", 1)],
            ),
        ];
        for (what, src, want) in cases {
            let got = declared_names(src);
            let want: Vec<(String, usize)> =
                want.iter().map(|(n, l)| ((*n).to_owned(), *l)).collect();
            assert_eq!(got, want, "{what}");
        }
    }

    /// The name check over whole trees: a refused NAME, a blind walk and a short count each fail;
    /// `target`, reserved and non-canonical NAMEs are not graded.
    #[test]
    fn check_declared_names_over_trees() {
        let decl = |name: &str| format!("c.env(\"{name}\", v);\n");
        let enough: String = (0..MIN_CANONICAL_NAMES)
            .map(|i| decl(&format!("NAME_{i}")))
            .collect();
        let long_run = "A".repeat(hylla_config::EnvVarName::MAX_SEGMENT_LEN + 1);
        let reserved = hylla_config::RESERVED_ENV_NAMES[0].0;
        type Files = Vec<(&'static str, String)>;
        let cases: Vec<(&str, Files, Option<&str>)> = vec![
            ("every root declares NAMEs that parse", vec![], None),
            (
                "a run past the segment bound is refused, named with its place",
                vec![("crates/b/src/lib.rs", decl(&long_run))],
                Some("crates/b/src/lib.rs:1"),
            ),
            (
                "a NAME under target is not read",
                vec![("crates/b/target/x.rs", decl(&long_run))],
                None,
            ),
            (
                "reserved and non-canonical NAMEs are not graded",
                vec![(
                    "crates/b/src/lib.rs",
                    decl(reserved) + &decl("ProgramFiles"),
                )],
                None,
            ),
            (
                "a root with no declarations is a blind walk",
                vec![("app/src-tauri/src/lib.rs", String::new())],
                Some("app/src-tauri/src yielded 0 names"),
            ),
            (
                "too few canonical NAMEs",
                vec![("crates/a/src/lib.rs", decl("ONLY"))],
                Some("below the"),
            ),
        ];
        for (what, overrides, want_err) in cases {
            let dir = tempfile::tempdir().unwrap();
            let mut files = vec![
                ("crates/a/src/lib.rs", enough.clone()),
                ("xtask/src/main.rs", decl("XTASK_NAME")),
                ("app/src-tauri/src/lib.rs", decl("SHELL")),
            ];
            for (path, body) in overrides {
                files.retain(|(p, _)| *p != path);
                files.push((path, body));
            }
            for (path, body) in &files {
                let path = dir.path().join(path);
                std::fs::create_dir_all(path.parent().unwrap()).unwrap();
                write_file(&path, body);
            }
            let got = check_declared_names(dir.path());
            match want_err {
                None => got.unwrap_or_else(|e| panic!("{what}: {e:#}")),
                Some(want) => {
                    let err = format!("{:#}", got.expect_err(what));
                    assert!(err.contains(want), "{what}: {err}");
                }
            }
        }
    }

    fn write_file(path: &Path, content: &str) {
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(content.as_bytes()).unwrap();
    }
}
