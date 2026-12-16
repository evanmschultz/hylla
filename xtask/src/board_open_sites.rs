//! Every production open of a SQLite graph file is accounted for, and only
//! `hylla-work`'s own openers open in the board role.
//!
//! The board file may carry the Compact stamp; a corpus open refuses it. So a
//! production open of `work.db` that bypasses `hylla_work::open_sqlite_at` and
//! `WorkGraph`'s second handles would refuse a converted board, or worse open
//! one as a corpus. No type can tell which path a caller passes, so this check
//! reads the production source of every crate, the two app shells and xtask,
//! and holds the open sites to [`INVENTORY`]. A new site fails it until it is
//! classified: board opens go through `hylla_work`, corpus opens are listed
//! there with the file they open.
//!
//! It is a lint check rather than a test of one crate, so a new open in any
//! crate fails the change that adds it: the lint job runs for every change
//! that is not prose.
//!
//! Production source is what a crate root reaches through `mod` without a
//! `cfg(test)` on the way; `cfg(test)` items inside a file are cut by the
//! indentation rustfmt gives them. Comments are kept, so a comment that names
//! an open counts. Integration tests, benches and examples are not production.
//!
//! The tokens below are built with `concat!` so this file's own production
//! text names no open and no role.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};

/// The adapter's opening constructors: the file opens and the in-memory open
/// that takes a role.
const OPEN_TOKENS: [&str; 5] = [
    concat!("SqliteStorage::", "open_local("),
    concat!("SqliteStorage::", "open_local_as("),
    concat!("SqliteStorage::", "open_read_only("),
    concat!("SqliteStorage::", "open_corpus_file("),
    concat!("SqliteStorage::", "open_in_memory_as("),
];

/// The board role. Only `hylla-work` opens in it.
const WORK_ROLE: &str = concat!("StoreRole::", "Work");

/// The one open the board's opener makes, in the work role.
const WORK_OPEN: &str = concat!(
    "SqliteStorage::",
    "open_local_as(path.as_std_path(), StoreRole::",
    "Work)"
);

/// The one open the in-memory board opener makes, in the work role.
const WORK_OPEN_IN_MEMORY: &str =
    concat!("SqliteStorage::", "open_in_memory_as(StoreRole::", "Work)");

/// Where the board role may be named in production: the adapter that defines
/// and reads it, and the board's openers.
const ADAPTER_SOURCE: &str = "crates/hylla-storage-sqlite/src/";
const WORK_OPENERS: &str = "crates/hylla-work/src/lib.rs";

/// The app shells and xtask, scanned beside every `crates/*/src`.
const SHELLS: [&str; 3] = ["app/src-tauri/src", "mobile/src-tauri/src", "xtask/src"];

/// Fewer production files than this means the scan lost its roots.
const MIN_FILES: usize = 200;

/// Every production open site, `(file, open count, what it opens)`.
const INVENTORY: &[(&str, usize, &str)] = &[
    // The board: `open_sqlite_at` and `open_in_memory`, in the work role.
    (
        "crates/hylla-work/src/lib.rs",
        2,
        "work.db and an in-memory board, board role",
    ),
    // The ordinary corpus connection and the read-only graph serve.
    ("crates/hylla-cli/src/cmd/common.rs", 2, "hylla.db, corpus"),
    (
        "crates/hylla-runtime/src/graph_target.rs",
        1,
        "hylla.db, read-only corpus lookup for the launch branch",
    ),
    // The desktop app's corpus file. Its `:memory:` sentinel opens no file.
    ("app/src-tauri/src/hylla.rs", 1, "hylla.db, corpus"),
    // The dev server's `--db` corpus.
    (
        "crates/hylla-fe-api/src/bin/devserver.rs",
        1,
        "hylla.db, corpus",
    ),
];

/// Runs the check on the repository at `root`: prints one line when every
/// open is classified, else fails naming each unclassified site.
pub fn check(root: &Path) -> Result<()> {
    check_with(root, INVENTORY, MIN_FILES)
}

fn check_with(root: &Path, inventory: &[(&str, usize, &str)], min_files: usize) -> Result<()> {
    let scan = scan(root)?;
    let problems = problems(&scan, inventory, min_files);
    if problems.is_empty() {
        println!(
            "board-open-sites: {} production files scanned; all {} graph-file opens are in the inventory",
            scan.files,
            scan.opens.values().map(Vec::len).sum::<usize>()
        );
        return Ok(());
    }
    bail!(
        "board-open-sites: {} problem(s):\n  {}\nA board open goes through hylla_work::open_sqlite_at. \
         A corpus open gets a line in INVENTORY in xtask/src/board_open_sites.rs, with the file \
         it opens and why.",
        problems.len(),
        problems.join("\n  ")
    )
}

/// What the scan found in the production source.
struct Scan {
    /// Production files read.
    files: usize,
    /// Each file with an open, and the line of each open (repeated per open).
    opens: BTreeMap<String, Vec<usize>>,
    /// `file:line` of each production line naming the board role outside its homes.
    role_named: Vec<String>,
    /// How often the board's file opener opens in the work role.
    work_opens: usize,
    /// How often the in-memory board opener opens in the work role.
    work_memory_opens: usize,
}

fn scan(root: &Path) -> Result<Scan> {
    let root = root
        .canonicalize()
        .with_context(|| format!("board-open-sites: no repository at {}", root.display()))?;
    let mut scan = Scan {
        files: 0,
        opens: BTreeMap::new(),
        role_named: Vec::new(),
        work_opens: 0,
        work_memory_opens: 0,
    };
    for src in source_dirs(&root)? {
        for (file, kept) in production_files(crate_roots(&src)?)? {
            scan.files += 1;
            let name = relative(&root, &file)?;
            for (line, text) in &kept {
                let opens: usize = OPEN_TOKENS.iter().map(|t| text.matches(t).count()).sum();
                for _ in 0..opens {
                    scan.opens.entry(name.clone()).or_default().push(*line);
                }
                if text.contains(WORK_ROLE)
                    && !name.starts_with(ADAPTER_SOURCE)
                    && name != WORK_OPENERS
                {
                    scan.role_named.push(format!("{name}:{line}"));
                }
                if name == WORK_OPENERS {
                    scan.work_opens += text.matches(WORK_OPEN).count();
                    scan.work_memory_opens += text.matches(WORK_OPEN_IN_MEMORY).count();
                }
            }
        }
    }
    Ok(scan)
}

/// Each way `scan` differs from `inventory`, one line each.
fn problems(scan: &Scan, inventory: &[(&str, usize, &str)], min_files: usize) -> Vec<String> {
    let mut out = Vec::new();
    if scan.files < min_files {
        out.push(format!(
            "the scan reached only {} production files, fewer than {min_files}: its roots moved; \
             point source_dirs in xtask/src/board_open_sites.rs at them",
            scan.files
        ));
    }
    let listed: BTreeMap<&str, usize> = inventory.iter().map(|(f, n, _)| (*f, *n)).collect();
    for (file, lines) in &scan.opens {
        match listed.get(file.as_str()) {
            None => {
                for line in lines {
                    out.push(format!(
                        "{file}:{line}: a production open of a graph file is not in the inventory"
                    ));
                }
            }
            Some(&n) if n != lines.len() => {
                let at: Vec<String> = lines.iter().map(usize::to_string).collect();
                out.push(format!(
                    "{file}: the inventory lists {n} open(s), the scan found {} (lines {}); \
                     classify each and fix its INVENTORY line",
                    lines.len(),
                    at.join(", ")
                ));
            }
            Some(_) => {}
        }
    }
    for (file, n) in &listed {
        if !scan.opens.contains_key(*file) {
            out.push(format!(
                "{file}: the inventory lists {n} open(s), the scan found none; remove or fix its \
                 INVENTORY line"
            ));
        }
    }
    if scan.work_opens != 1 {
        out.push(format!(
            "{WORK_OPENERS}: the board opener must open in the work role once (`{WORK_OPEN}`; \
             hylla_work::open_sqlite_at and hylla_work::open_in_memory both open in it); found {}",
            scan.work_opens
        ));
    }
    if scan.work_memory_opens != 1 {
        out.push(format!(
            "{WORK_OPENERS}: the in-memory board opener must open in the work role once \
             (`{WORK_OPEN_IN_MEMORY}`; hylla_work::open_sqlite_at and hylla_work::open_in_memory \
             both open in it); found {}",
            scan.work_memory_opens
        ));
    }
    for site in &scan.role_named {
        out.push(format!(
            "{site}: names {WORK_ROLE}; only hylla-work's openers and the storage adapter open in \
             the board role"
        ));
    }
    out
}

/// The `src` folders whose crate roots are scanned.
fn source_dirs(root: &Path) -> Result<Vec<PathBuf>> {
    let crates = root.join("crates");
    let mut dirs = Vec::new();
    for entry in std::fs::read_dir(&crates)
        .with_context(|| format!("board-open-sites: cannot read {}", crates.display()))?
    {
        let src = entry?.path().join("src");
        if src.is_dir() {
            dirs.push(src);
        }
    }
    for shell in SHELLS {
        let src = root.join(shell);
        if !src.is_dir() {
            bail!(
                "board-open-sites: {shell} moved; point SHELLS in xtask/src/board_open_sites.rs at it"
            );
        }
        dirs.push(src);
    }
    dirs.sort();
    Ok(dirs)
}

/// The crate roots in `src`: the library, the binary, and each `bin` target.
fn crate_roots(src: &Path) -> Result<Vec<PathBuf>> {
    let mut roots: Vec<PathBuf> = ["lib.rs", "main.rs"]
        .iter()
        .map(|name| src.join(name))
        .filter(|path| path.is_file())
        .collect();
    if let Ok(entries) = std::fs::read_dir(src.join("bin")) {
        for entry in entries {
            let path = entry?.path();
            if path.extension().is_some_and(|ext| ext == "rs") {
                roots.push(path);
            } else if path.join("main.rs").is_file() {
                roots.push(path.join("main.rs"));
            }
        }
    }
    Ok(roots)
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

/// The production lines of `text`, each with its 1-based number, without its
/// `cfg(test)` items; and the out-of-line modules it declares outside them.
fn production_text(text: &str) -> (Vec<(usize, String)>, Vec<ModDecl>) {
    let lines: Vec<&str> = text.lines().collect();
    let mut kept = Vec::new();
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
        for (at, line) in lines.iter().enumerate().take(index + 1).skip(start) {
            kept.push((at + 1, (*line).to_owned()));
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
    let dir = parent.parent()?;
    if let Some(path) = &decl.path {
        return Some(dir.join(path));
    }
    let mut base = if owns_folder || parent.file_name().is_some_and(|name| name == "mod.rs") {
        dir.to_path_buf()
    } else {
        dir.join(parent.file_stem()?)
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

/// Every production file reached from `roots`, with its production lines.
fn production_files(roots: Vec<PathBuf>) -> Result<BTreeMap<PathBuf, Vec<(usize, String)>>> {
    let mut seen = BTreeMap::new();
    let mut queue: Vec<(PathBuf, bool)> = roots.into_iter().map(|root| (root, true)).collect();
    while let Some((file, is_root)) = queue.pop() {
        let file = file
            .canonicalize()
            .with_context(|| format!("board-open-sites: cannot resolve {}", file.display()))?;
        if seen.contains_key(&file) {
            continue;
        }
        let text = std::fs::read_to_string(&file)
            .with_context(|| format!("board-open-sites: cannot read {}", file.display()))?;
        let (kept, mods) = production_text(&text);
        for decl in &mods {
            let Some(child) = module_file(&file, is_root, decl) else {
                bail!(
                    "board-open-sites: {}: module {} has no file the scan can find",
                    file.display(),
                    decl.name
                );
            };
            queue.push((child, false));
        }
        seen.insert(file, kept);
    }
    Ok(seen)
}

fn relative(root: &Path, file: &Path) -> Result<String> {
    Ok(file
        .strip_prefix(root)
        .with_context(|| {
            format!(
                "board-open-sites: {} is outside the repository",
                file.display()
            )
        })?
        .to_string_lossy()
        .replace('\\', "/"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The cut is what keeps the inventory to production: a test module, a
    /// test item and an out-of-line test module are all left out, and what
    /// follows them is kept, with its own line number.
    #[test]
    fn the_production_cut_drops_test_items_and_keeps_the_rest() {
        let text = [
            "use a;",
            "#[cfg(test)]",
            "mod helpers;",
            "mod real;",
            "#[cfg(test)]",
            "#[path = \"x_tests.rs\"]",
            "mod x_tests;",
            "#[cfg(test)]",
            "fn only_in_tests() {",
            "    SqliteStorage::open_local(p);",
            "}",
            "#[cfg(test)]",
            "const LIST: [&str; 1] = [",
            "    \"a\",",
            "];",
            "#[cfg(any(test, feature = \"x\"))]",
            "async fn long_signature(",
            "    a: u8,",
            ") -> u8 {",
            "    SqliteStorage::open_local(s);",
            "}",
            "fn kept() {",
            "    SqliteStorage::open_local(q);",
            "}",
            "#[cfg(test)]",
            "mod tests {",
            "    fn inner() {",
            "        SqliteStorage::open_local(r);",
            "    }",
            "}",
            "fn after() {}",
        ]
        .join("\n");
        let (kept, mods) = production_text(&text);
        let opens: Vec<usize> = kept
            .iter()
            .filter(|(_, l)| l.contains("SqliteStorage::open_local("))
            .map(|(at, _)| *at)
            .collect();
        assert_eq!(opens, vec![23]);
        assert!(kept.iter().any(|(at, l)| *at == 31 && l == "fn after() {}"));
        assert_eq!(
            mods.iter().map(|m| m.name.as_str()).collect::<Vec<_>>(),
            vec!["real"]
        );
    }

    const BOARD_OPENER: &str = "pub fn open() {\n    SqliteStorage::open_local_as(path.as_std_path(), StoreRole::Work);\n    SqliteStorage::open_in_memory_as(StoreRole::Work);\n}\n";

    /// A small repository: the board opener, the adapter, the shells, and the
    /// files a case adds.
    fn tree(extra: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().expect("tempdir");
        let base: [(&str, &str); 5] = [
            ("crates/hylla-work/src/lib.rs", BOARD_OPENER),
            (
                "crates/hylla-storage-sqlite/src/lib.rs",
                "pub enum StoreRole { Work }\nfn f() { let _ = StoreRole::Work; }\n",
            ),
            ("app/src-tauri/src/main.rs", "fn main() {}\n"),
            ("mobile/src-tauri/src/lib.rs", "pub fn f() {}\n"),
            ("xtask/src/main.rs", "fn main() {}\n"),
        ];
        for (path, text) in base.iter().chain(extra) {
            let at = dir.path().join(path);
            std::fs::create_dir_all(at.parent().expect("parent")).expect("mkdir");
            std::fs::write(at, text).expect("write");
        }
        dir
    }

    const WORK: (&str, usize, &str) = ("crates/hylla-work/src/lib.rs", 2, "board");
    const CLI: (&str, usize, &str) = ("crates/hylla-cli/src/lib.rs", 1, "corpus");

    #[test]
    fn the_check_holds_the_open_sites_to_the_inventory() {
        struct Case {
            name: &'static str,
            files: &'static [(&'static str, &'static str)],
            inventory: &'static [(&'static str, usize, &'static str)],
            min_files: usize,
            // `None`: the check passes; `Some(text)`: it fails naming `text`.
            fails_with: Option<&'static str>,
        }
        let cases = [
            Case {
                name: "an unlisted open fails naming its file and line",
                files: &[(
                    "crates/hylla-cli/src/lib.rs",
                    "pub fn f() {}\n\npub fn g() {\n    SqliteStorage::open_local(x);\n}\n",
                )],
                inventory: &[WORK],
                min_files: 1,
                fails_with: Some(
                    "crates/hylla-cli/src/lib.rs:4: a production open of a graph file is not in the inventory",
                ),
            },
            Case {
                name: "a listed open passes",
                files: &[(
                    "crates/hylla-cli/src/lib.rs",
                    "pub fn g() {\n    SqliteStorage::open_read_only(x);\n}\n",
                )],
                inventory: &[WORK, CLI],
                min_files: 1,
                fails_with: None,
            },
            Case {
                name: "an open inside cfg(test) is not production",
                files: &[(
                    "crates/hylla-cli/src/lib.rs",
                    "pub fn f() {}\n#[cfg(test)]\nmod tests {\n    fn t() {\n        SqliteStorage::open_local(x);\n    }\n}\n",
                )],
                inventory: &[WORK],
                min_files: 1,
                fails_with: None,
            },
            Case {
                name: "an open in a module the crate root reaches is found",
                files: &[
                    ("crates/hylla-cli/src/lib.rs", "mod cmd;\n"),
                    (
                        "crates/hylla-cli/src/cmd.rs",
                        "fn g() {\n    SqliteStorage::open_corpus_file(x);\n}\n",
                    ),
                ],
                inventory: &[WORK],
                min_files: 1,
                fails_with: Some("crates/hylla-cli/src/cmd.rs:2:"),
            },
            Case {
                name: "a listed site that is gone fails",
                files: &[],
                inventory: &[WORK, CLI],
                min_files: 1,
                fails_with: Some(
                    "crates/hylla-cli/src/lib.rs: the inventory lists 1 open(s), the scan found none",
                ),
            },
            Case {
                name: "the board role named outside its two homes fails",
                files: &[(
                    "crates/hylla-mcp/src/lib.rs",
                    "pub fn f() {\n    let _ = StoreRole::Work;\n}\n",
                )],
                inventory: &[WORK],
                min_files: 1,
                fails_with: Some("crates/hylla-mcp/src/lib.rs:2: names StoreRole::Work"),
            },
            Case {
                name: "a blind scan fails",
                files: &[],
                inventory: &[WORK],
                min_files: 100,
                fails_with: Some("the scan reached only 5 production files, fewer than 100"),
            },
        ];
        for case in cases {
            let dir = tree(case.files);
            let got = check_with(dir.path(), case.inventory, case.min_files);
            match (case.fails_with, got) {
                (None, Ok(())) => {}
                (None, Err(e)) => panic!("{}: failed: {e:#}", case.name),
                (Some(text), Ok(())) => panic!("{}: passed; expected {text:?}", case.name),
                (Some(text), Err(e)) => {
                    let e = format!("{e:#}");
                    assert!(e.contains(text), "{}: {e}", case.name);
                }
            }
        }
    }

    /// The board opener without its work-role open fails.
    #[test]
    fn the_board_opener_must_open_in_the_work_role() {
        let dir = tree(&[]);
        std::fs::write(
            dir.path().join("crates/hylla-work/src/lib.rs"),
            "pub fn f() {}\n",
        )
        .expect("write");
        let e = format!("{:#}", check_with(dir.path(), &[], 1).expect_err("passed"));
        assert!(
            e.contains("the board opener must open in the work role once"),
            "{e}"
        );
    }

    /// The in-memory board opener must open in the work role: one that opens
    /// in the corpus role is refused. Without the in-memory check this passes,
    /// because the file opener's token alone is still found once.
    #[test]
    fn the_in_memory_board_opener_must_open_in_the_work_role() {
        let dir = tree(&[]);
        std::fs::write(
            dir.path().join("crates/hylla-work/src/lib.rs"),
            "pub fn open() {\n    SqliteStorage::open_local_as(path.as_std_path(), StoreRole::Work);\n    SqliteStorage::open_in_memory_as(StoreRole::Corpus);\n}\n",
        )
        .expect("write");
        let e = format!("{:#}", check_with(dir.path(), &[], 1).expect_err("passed"));
        assert!(
            e.contains("the in-memory board opener must open in the work role once"),
            "{e}"
        );
        assert!(e.contains("hylla_work::open_in_memory"), "{e}");
    }

    /// The repository itself passes, and this file names no open in its
    /// production text.
    #[test]
    fn the_repository_passes() {
        let root = crate::workspace_root().expect("workspace root");
        check(&root).expect("board-open-sites on the repository");
        let scan = scan(&root).expect("scan");
        assert!(!scan.opens.contains_key("xtask/src/board_open_sites.rs"));
    }
}
