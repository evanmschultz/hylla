//! GUARD: every production open of a SQLite graph file is accounted for, and
//! only `hylla-work`'s own openers open in the board role.
//!
//! The board file may carry the Compact stamp; a corpus open refuses it. So a
//! production open of `work.db` that bypasses `hylla_work::open_sqlite_at` and
//! `WorkGraph`'s second handles would refuse a converted board, or worse open
//! one as a corpus. No type can tell which path a caller passes, so this test
//! reads the production source of every crate and the two app shells and
//! holds the open sites to the inventory below. A new site fails it until it
//! is classified: board opens go through `hylla_work`, corpus opens are
//! listed here with the file they open.
//!
//! Production source is what a crate root reaches through `mod` without a
//! `cfg(test)` on the way; `cfg(test)` items inside a file are cut by the
//! indentation rustfmt gives them. Integration tests, benches and examples
//! are not production.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

/// The adapter's file-opening constructors.
const OPEN_TOKENS: [&str; 3] = [
    "SqliteStorage::open_local(",
    "SqliteStorage::open_local_as(",
    "SqliteStorage::open_read_only(",
];

/// The board role. Only `hylla-work` opens in it.
const WORK_ROLE: &str = "StoreRole::Work";

/// Where the board role may be named in production: the adapter that defines
/// and reads it, and the board's openers.
const ADAPTER_SOURCE: &str = "crates/hylla-storage-sqlite/src/";
const WORK_OPENERS: &str = "crates/hylla-work/src/lib.rs";

/// Every production open site, `(file, open count)`, with what it opens.
const INVENTORY: &[(&str, usize, &str)] = &[
    // The board: `open_sqlite_at` and `WorkGraph::trying_vectors`, both in
    // the work role.
    ("crates/hylla-work/src/lib.rs", 2, "work.db, board role"),
    // The corpus the CLI and its serve resolve.
    ("crates/hylla-cli/src/cmd/common.rs", 1, "hylla.db, corpus"),
    // The desktop app's corpus.
    ("app/src-tauri/src/hylla.rs", 1, "hylla.db, corpus"),
    // The dev server's `--db` corpus.
    (
        "crates/hylla-fe-api/src/bin/devserver.rs",
        1,
        "hylla.db, corpus",
    ),
    // The search benchmark's corpus.
    (
        "crates/hylla-bench/src/bin/hylla-bench-search.rs",
        1,
        "hylla.db, corpus",
    ),
];

fn repo_root() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../..")
        .canonicalize()
        .expect("repository root")
}

/// The `src` folders whose crate roots are scanned.
fn source_dirs(root: &Path) -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = std::fs::read_dir(root.join("crates"))
        .expect("crates")
        .map(|entry| entry.expect("entry").path().join("src"))
        .filter(|src| src.is_dir())
        .collect();
    for shell in ["app/src-tauri/src", "mobile/src-tauri/src", "xtask/src"] {
        let src = root.join(shell);
        assert!(src.is_dir(), "{shell} moved; point the guard at it");
        dirs.push(src);
    }
    dirs.sort();
    dirs
}

/// The crate roots in `src`: the library, the binary, and each `bin` target.
fn crate_roots(src: &Path) -> Vec<PathBuf> {
    let mut roots: Vec<PathBuf> = ["lib.rs", "main.rs"]
        .iter()
        .map(|name| src.join(name))
        .filter(|path| path.is_file())
        .collect();
    if let Ok(entries) = std::fs::read_dir(src.join("bin")) {
        for entry in entries {
            let path = entry.expect("entry").path();
            if path.extension().is_some_and(|ext| ext == "rs") {
                roots.push(path);
            } else if path.join("main.rs").is_file() {
                roots.push(path.join("main.rs"));
            }
        }
    }
    roots
}

fn indent(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn is_test_cfg(attribute: &str) -> bool {
    let compact: String = attribute.chars().filter(|c| !c.is_whitespace()).collect();
    compact.starts_with("#[cfg(test") || compact.starts_with("#[cfg(any(test")
}

/// A `mod` declaration found in production text: its name, `#[path]`, and
/// the inline modules it sits in.
struct ModDecl {
    name: String,
    path: Option<String>,
    inside: Vec<String>,
}

/// `text` without its `cfg(test)` items, and the out-of-line modules it
/// declares outside them.
fn production_text(text: &str) -> (String, Vec<ModDecl>) {
    let lines: Vec<&str> = text.lines().collect();
    let mut kept = String::new();
    let mut mods = Vec::new();
    // Open inline modules, `(name, indentation)`.
    let mut inline: Vec<(String, usize)> = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        if let Some((_, depth)) = inline.last()
            && indent(lines[index]) == *depth
            && lines[index].trim_start().starts_with('}')
        {
            inline.pop();
        }
        // An attribute run, then the item it annotates.
        let start = index;
        while index < lines.len() && lines[index].trim_start().starts_with("#[") {
            index += 1;
        }
        let attributes = &lines[start..index];
        if index >= lines.len() {
            break;
        }
        let item = lines[index];
        let trimmed = item.trim();
        if attributes.iter().any(|line| is_test_cfg(line)) {
            index = item_end(&lines, index) + 1;
            continue;
        }
        if let Some(name) = out_of_line_mod(trimmed) {
            let path = attributes.iter().find_map(|line| {
                let line = line.trim();
                line.strip_prefix("#[path = \"")
                    .and_then(|rest| rest.strip_suffix("\"]"))
                    .map(str::to_owned)
            });
            mods.push(ModDecl {
                name,
                path,
                inside: inline.iter().map(|(name, _)| name.clone()).collect(),
            });
        } else if let Some(name) = trimmed
            .strip_suffix(" {")
            .and_then(|head| out_of_line_mod(&format!("{head};")))
        {
            inline.push((name, indent(item)));
        }
        for line in &lines[start..=index] {
            kept.push_str(line);
            kept.push('\n');
        }
        index += 1;
    }
    (kept, mods)
}

/// The last line of the item starting at `start`: the line itself when it ends
/// the item with `;`, else the first later line at the item's indentation that
/// closes it (`}`, `]` or `)`, ending in `}` or `;`), as rustfmt lays it out.
fn item_end(lines: &[&str], start: usize) -> usize {
    let first = lines[start].trim();
    if first.ends_with(';') || first.ends_with('}') {
        return start;
    }
    let depth = indent(lines[start]);
    (start + 1..lines.len())
        .find(|&at| {
            let line = lines[at].trim();
            indent(lines[at]) == depth
                && line.starts_with(['}', ']', ')'])
                && line.ends_with(['}', ';'])
        })
        .unwrap_or(lines.len() - 1)
}

/// `mod name;` (any visibility) names `name`.
fn out_of_line_mod(line: &str) -> Option<String> {
    let rest = line.strip_suffix(';')?;
    let rest = rest
        .strip_prefix("pub(crate) ")
        .or_else(|| rest.strip_prefix("pub(super) "))
        .or_else(|| rest.strip_prefix("pub "))
        .unwrap_or(rest);
    let name = rest.strip_prefix("mod ")?;
    (!name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_'))
        .then(|| name.to_owned())
}

/// The file a module declared in `parent` lives in. A crate root and a
/// `mod.rs` own their folder; any other file owns the folder of its stem. A
/// `#[path]` is relative to the declaring file's folder.
fn module_file(parent: &Path, owns_folder: bool, decl: &ModDecl) -> Option<PathBuf> {
    let dir = parent.parent().expect("parent dir");
    if let Some(path) = &decl.path {
        return Some(dir.join(path));
    }
    let mut base = if owns_folder || parent.file_name().is_some_and(|name| name == "mod.rs") {
        dir.to_path_buf()
    } else {
        dir.join(parent.file_stem().expect("stem"))
    };
    for name in &decl.inside {
        base.push(name);
    }
    [
        base.join(format!("{}.rs", decl.name)),
        base.join(&decl.name).join("mod.rs"),
    ]
    .into_iter()
    .find(|path| path.is_file())
}

/// Every production file reached from `roots`, with its production text.
fn production_files(roots: Vec<PathBuf>) -> BTreeMap<PathBuf, String> {
    let mut seen = BTreeMap::new();
    let mut queue: Vec<(PathBuf, bool)> = roots.into_iter().map(|root| (root, true)).collect();
    while let Some((file, is_root)) = queue.pop() {
        let file = file.canonicalize().expect("source file");
        if seen.contains_key(&file) {
            continue;
        }
        let text = std::fs::read_to_string(&file).expect("read source");
        let (kept, mods) = production_text(&text);
        for decl in &mods {
            let child = module_file(&file, is_root, decl).unwrap_or_else(|| {
                panic!(
                    "{}: module {} has no file the scan can find",
                    file.display(),
                    decl.name
                )
            });
            queue.push((child, false));
        }
        seen.insert(file, kept);
    }
    seen
}

fn relative(root: &Path, file: &Path) -> String {
    file.strip_prefix(root)
        .expect("inside the repository")
        .to_string_lossy()
        .replace('\\', "/")
}

#[test]
fn every_production_open_of_a_graph_file_is_classified() {
    let root = repo_root();
    let mut found: BTreeMap<String, usize> = BTreeMap::new();
    let mut role_named: Vec<String> = Vec::new();
    let mut work_opens = 0;
    let mut scanned = 0;
    for src in source_dirs(&root) {
        for (file, text) in production_files(crate_roots(&src)) {
            scanned += 1;
            let name = relative(&root, &file);
            let opens: usize = OPEN_TOKENS
                .iter()
                .map(|token| text.matches(token).count())
                .sum();
            if opens > 0 {
                *found.entry(name.clone()).or_default() += opens;
            }
            if text.contains(WORK_ROLE) && !name.starts_with(ADAPTER_SOURCE) && name != WORK_OPENERS
            {
                role_named.push(name.clone());
            }
            if name == WORK_OPENERS {
                work_opens = text
                    .matches(&format!(
                        "SqliteStorage::open_local_as(path.as_std_path(), {WORK_ROLE})"
                    ))
                    .count();
            }
        }
    }
    assert!(scanned > 200, "the scan reached only {scanned} files");
    let expected: BTreeMap<String, usize> = INVENTORY
        .iter()
        .map(|(file, count, _)| ((*file).to_owned(), *count))
        .collect();
    assert_eq!(
        found, expected,
        "a production open of a graph file is not in the inventory: a board open goes \
         through hylla_work::open_sqlite_at; a corpus open is listed with what it opens"
    );
    assert_eq!(
        work_opens, 2,
        "both hylla-work openers must open the board in the work role"
    );
    assert_eq!(
        role_named,
        Vec::<String>::new(),
        "only hylla-work opens in the board role"
    );
}

/// The cut is what keeps the inventory to production: a test module, a test
/// item and an out-of-line test module are all left out, and what follows
/// them is kept.
#[test]
fn the_production_cut_drops_test_items_and_keeps_the_rest() {
    let text = "\
use a;
#[cfg(test)]
mod helpers;
mod real;
#[cfg(test)]
#[path = \"x_tests.rs\"]
mod x_tests;
#[cfg(test)]
fn only_in_tests() {
    SqliteStorage::open_local(p);
}
#[cfg(test)]
const LIST: [&str; 1] = [
    \"a\",
];
#[cfg(any(test, feature = \"x\"))]
async fn long_signature(
    a: u8,
) -> u8 {
    SqliteStorage::open_local(s);
}
fn kept() {
    SqliteStorage::open_local(q);
}
#[cfg(test)]
mod tests {
    fn inner() {
        SqliteStorage::open_local(r);
    }
}
fn after() {}
";
    let (kept, mods) = production_text(text);
    assert_eq!(kept.matches("SqliteStorage::open_local(").count(), 1);
    assert!(kept.contains("fn after()"));
    assert_eq!(
        mods.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
        vec!["real"]
    );
}
