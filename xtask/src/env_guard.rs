//! Gate: `std::env::var`/`var_os`/`vars`/`vars_os` reads are banned outside
//! `hylla-config`, the SOLE env/config reader (HYLLA.md §10; INV-010's
//! falsifier is "a `std::env` read outside `hylla-config`").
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
//!    inline or out-of-line (a file its parent declares `#[cfg(test)] mod x;`).
//! 4. `env::args`/`env::args_os` (process argv, not an env var read) is
//!    never flagged — only `var`/`var_os`/`vars`/`vars_os`.
//! 5. `app/src-tauri/src/modules/**` — the vendored terminal shell's OWN
//!    terminal-emulation modules (pty/shell_init, lsp/env, workspace,
//!    history, agent). WHY: `app/` is a hard-fork excluded from the cargo
//!    workspace (HYLLA.md §10); those modules read SHELL/PATH/ZDOTDIR/
//!    HISTFILE/APPDIR/etc. to EMULATE a terminal — a terminal's own env
//!    conventions, not hylla config. The HYLLA integration edge
//!    (`app/src-tauri/src/hylla.rs`, `lib.rs`) stays GUARDED: it must
//!    still route env through `hylla-config` (INV-010).
//!
//! `xtask` itself is exempt by construction: [`scan_roots`] only walks
//! `crates/*/src` and the Tauri shells' `src`, never `xtask/`.

use std::collections::HashMap;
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

/// Runs the gate: scans the workspace, prints every violation, and returns
/// `Err` (failing the `ci` step) if any were found.
pub fn check(workspace_root: &Path) -> Result<()> {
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
        "std::env is read outside hylla-config (INV-010): route these through \
         hylla_config::Cascade instead, or move the call into a #[cfg(test)]/tests/ block"
    );
}

/// Scans the workspace and returns every violation found (empty = clean).
/// Exposed separately from [`check`] so the xtask self-test (plant a
/// violation, assert it's caught, remove it) can assert on the returned
/// list instead of parsing stdout.
pub fn scan(workspace_root: &Path) -> Result<Vec<Violation>> {
    let mut violations = Vec::new();
    for root in scan_roots(workspace_root) {
        if !root.is_dir() {
            continue;
        }
        let mut files = Vec::new();
        collect_rs_files(&root, &mut files)?;
        let path_decls = path_declarations(&files)?;
        for file in files {
            if is_exempt_path(&file) || is_cfg_test_module_file(&file, &path_decls)? {
                continue;
            }
            violations.extend(scan_file(&file)?);
        }
    }
    Ok(violations)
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

/// Exemption (3) for the out-of-line form: `path` is the body of a module
/// that its parent declares as `#[cfg(test)] mod <name>;`, or of a module
/// nested below one. Decided by the parent's declaration, never the file's
/// name, so a plain `mod tests;` stays guarded. A file some parent loads
/// through `#[path = "…"]` is decided by those declarations alone.
fn is_cfg_test_module_file(path: &Path, path_decls: &PathDecls) -> Result<bool> {
    if let Some(gated) = path_decls.get(&normalize(path)) {
        return Ok(gated.iter().all(|&g| g));
    }
    let Some((name, dir)) = module_name_and_dir(path) else {
        return Ok(false);
    };
    for parent in parent_module_files(dir) {
        if !parent.is_file() {
            continue;
        }
        if parent_gates_on_cfg_test(&parent, name)? {
            return Ok(true);
        }
        // `mod.rs`/`lib.rs`/`main.rs` and `<dir>.rs` cannot both be the
        // parent; the one that declares `name` decides.
        if declares_module(&parent, name)? {
            return is_cfg_test_module_file(&parent, path_decls);
        }
    }
    Ok(false)
}

/// Every file a `#[path = "…"] mod x;` loads, with whether each such
/// declaration is `#[cfg(test)]`-gated. A file can be loaded from several.
type PathDecls = HashMap<PathBuf, Vec<bool>>;

/// Resolves every top-level `#[path]` module declaration in `files`. The
/// Rust Reference (Items › Modules › "The `path` attribute", via Context7
/// `/rust-lang/reference`): on a module not inside an inline module block,
/// the path is relative to the directory of the declaring source file, for
/// mod-rs and non-mod-rs files alike. Inside an inline block the base
/// differs, so an indented declaration is not resolved and its file stays
/// guarded.
fn path_declarations(files: &[PathBuf]) -> Result<PathDecls> {
    let mut out = PathDecls::new();
    for file in files {
        let Some(dir) = file.parent() else {
            continue;
        };
        for decl in module_decls(file)? {
            if let (Some(rel), true) = (decl.path, decl.top_level) {
                out.entry(normalize(&dir.join(rel)))
                    .or_default()
                    .push(decl.gated);
            }
        }
    }
    Ok(out)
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

/// The module name a file defines and the directory its parent's
/// `mod <name>;` resolves from: `d/x.rs` → (`x`, `d`); `d/x/mod.rs` → (`x`,
/// `d`). Crate roots and non-UTF-8 names have no parent declaration.
fn module_name_and_dir(path: &Path) -> Option<(&str, &Path)> {
    let stem = path.file_stem()?.to_str()?;
    let dir = path.parent()?;
    match stem {
        "lib" | "main" => None,
        "mod" => Some((dir.file_name()?.to_str()?, dir.parent()?)),
        _ => Some((stem, dir)),
    }
}

/// The files that may hold `mod <name>;` for a module resolved from `dir`.
fn parent_module_files(dir: &Path) -> Vec<PathBuf> {
    let mut out = vec![dir.join("mod.rs"), dir.join("lib.rs"), dir.join("main.rs")];
    if let (Some(up), Some(name)) = (dir.parent(), dir.file_name()) {
        let mut sibling = name.to_os_string();
        sibling.push(".rs");
        out.push(up.join(sibling));
    }
    out
}

/// One out-of-line `mod <name>;` declaration line and its attribute run.
struct ModDecl {
    name: String,
    /// `#[cfg(test)]` sits in the attribute run directly above it.
    gated: bool,
    /// The `#[path = "…"]` value in that run, if any.
    path: Option<String>,
    /// The declaration line starts at column zero (not in an inline block).
    top_level: bool,
}

/// Every out-of-line `mod <name>;` declaration line in `file`.
fn module_decls(file: &Path) -> Result<Vec<ModDecl>> {
    let content =
        std::fs::read_to_string(file).with_context(|| format!("read {}", file.display()))?;
    let mut gated = false;
    let mut path = None;
    let mut out = Vec::new();
    for line in content.lines() {
        let t = line.trim();
        if t.is_empty() || t.starts_with("//") {
            continue;
        }
        if t.starts_with("#[") {
            gated |= t == "#[cfg(test)]";
            if let Some(p) = path_attr_value(t) {
                path = Some(p.to_owned());
            }
            continue;
        }
        if let Some(name) = declared_module_name(t) {
            out.push(ModDecl {
                name: name.to_owned(),
                gated,
                path: path.take(),
                top_level: !line.starts_with(char::is_whitespace),
            });
        }
        gated = false;
        path = None;
    }
    Ok(out)
}

/// `#[path = "x.rs"]` → `x.rs`.
fn path_attr_value(attr: &str) -> Option<&str> {
    let rest = attr.strip_prefix("#[path")?.trim_start();
    let rest = rest.strip_prefix('=')?.trim_start();
    let rest = rest.strip_prefix('"')?;
    let (value, tail) = rest.split_once('"')?;
    (tail.trim() == "]").then_some(value)
}

/// `[pub[(…)]] mod <name>;` → `name`.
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
    (!name.is_empty() && name.chars().all(is_ident_char)).then_some(name)
}

/// For each `mod <name>;` in `parent` that loads `<name>` by file name (no
/// `#[path]`), whether it is `#[cfg(test)]`-gated.
fn module_declarations(parent: &Path, name: &str) -> Result<Vec<bool>> {
    Ok(module_decls(parent)?
        .into_iter()
        .filter(|d| d.name == name && d.path.is_none())
        .map(|d| d.gated)
        .collect())
}

fn declares_module(parent: &Path, name: &str) -> Result<bool> {
    Ok(!module_declarations(parent, name)?.is_empty())
}

fn parent_gates_on_cfg_test(parent: &Path, name: &str) -> Result<bool> {
    let decls = module_declarations(parent, name)?;
    Ok(!decls.is_empty() && decls.iter().all(|&g| g))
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
        if line_starts_in_code {
            let trimmed = line.trim_start();

            // (3a) A whole-line `//` comment contributes nothing.
            if trimmed.starts_with("//") {
                continue;
            }

            if trimmed.starts_with("#[cfg(test)]") {
                pending_cfg_test = true;
            } else if !trimmed.starts_with('#') && !trimmed.is_empty() {
                let in_test_scope = test_scope_depth.is_some_and(|d| depth > d);
                if !in_test_scope {
                    out.push((idx + 1, line.to_string()));
                }
            }
        }

        // Lexer pass: adjust brace depth ONLY for code-context `{`/`}`, and
        // latch a pending cfg(test) onto the depth at which its block opens.
        let chars: Vec<char> = line.chars().collect();
        let n = chars.len();
        let mut i = 0;
        while i < n {
            match lex {
                Lex::Block(nest) => {
                    if chars[i] == '*' && i + 1 < n && chars[i + 1] == '/' {
                        lex = if nest <= 1 {
                            Lex::Code
                        } else {
                            Lex::Block(nest - 1)
                        };
                        i += 2;
                    } else if chars[i] == '/' && i + 1 < n && chars[i + 1] == '*' {
                        lex = Lex::Block(nest + 1);
                        i += 2;
                    } else {
                        i += 1;
                    }
                }
                Lex::Str => {
                    if chars[i] == '\\' {
                        i += 2; // skip the escaped char (incl. an escaped `"`)
                    } else if chars[i] == '"' {
                        lex = Lex::Code;
                        i += 1;
                    } else {
                        i += 1;
                    }
                }
                Lex::RawStr(hashes) => {
                    if chars[i] == '"' && raw_close_matches(&chars, i + 1, hashes) {
                        lex = Lex::Code;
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
                        lex = Lex::Block(1);
                        i += 2;
                        continue;
                    }
                    // String open — guard against a trailing identifier char
                    // so `for`/`error`/`sub` don't misfire as `r`/`b` prefixes.
                    let prefix_ok = i == 0 || !is_ident_char(chars[i - 1]);
                    if prefix_ok && let Some((new_lex, consumed)) = try_open_string(&chars, i) {
                        lex = new_lex;
                        i += consumed;
                        continue;
                    }
                    if c == '\'' {
                        if let Some(next) = char_literal_end(&chars, i) {
                            i = next; // char literal — its braces are inert
                            continue;
                        }
                        i += 1; // a lifetime tick — ordinary code
                        continue;
                    }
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
                    i += 1;
                }
            }
        }
    }

    Ok(out)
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
        check(dir.path()).unwrap();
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
    /// through hylla-config (INV-010) — and `crates/*/src` stays guarded.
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

    fn write_file(path: &Path, content: &str) {
        let mut f = std::fs::File::create(path).unwrap();
        f.write_all(content.as_bytes()).unwrap();
    }
}
