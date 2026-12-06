//! The real tree still has the shape `hylla-ingest`'s self-ingest test builds.
//!
//! That test, `SHAPE_SOURCE`, ingests a scratch repository that holds one
//! small file at each path its lists name, under the repository's own
//! `.hylla/ingest-ignore`. It reads nothing else of the tree, so it proves what the
//! declaration does to those paths only. This check proves the rest on the real
//! tree: each listed path is still tracked as the kind it names (a trailing `/`
//! names a folder), apart from the ones the test calls local only, and no
//! tracked Rust file of the app crates is left out of a self-ingest: by the
//! `.hylla/ingest-ignore`, by a skip-list folder above it, by a dot-named part
//! or by an SSH key name. Git answers the first with `ls-files --ignored
//! --exclude-from=.hylla/ingest-ignore`, the same gitignore rules, relative to
//! the root, that the ingest applies to its branch. Git reads the file from the
//! working tree, where the ingest reads the committed one, so an uncommitted
//! edit to it is judged here as if it were committed.
//!
//! The lists are parsed out of the test file, so there is one copy of them;
//! the test holds `SKIPPED_DIRS` to the shipped skip list.
//!
//! It is a lint check rather than a test of one crate, so a change anywhere
//! that breaks the shape fails: the lint job runs for every change that is not
//! prose.

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

/// The self-ingest test, which declares the shape.
const SHAPE_SOURCE: &str = "crates/hylla-ingest/tests/it/self_ingest_declaration.rs";

/// The ingest ignore, the one file the ingest honours, at the root only.
const IGNORE_FILE: &str = ".hylla/ingest-ignore";

/// The test's six lists.
#[derive(Debug, PartialEq, Eq)]
struct Shape {
    /// Paths the declaration leaves out.
    excluded: Vec<String>,
    /// Excluded paths the tree need not hold.
    local_only: Vec<String>,
    /// The app crates' folders.
    app_crates: Vec<String>,
    /// Rust files of the app crates the ingest reads.
    included_rust: Vec<String>,
    /// Folder names the skip list leaves out at any depth.
    skipped_dirs: Vec<String>,
    /// SSH key names that, with a dot after them, keep a file unread.
    key_names: Vec<String>,
}

/// Runs the check on the repository at `root`: prints one line when the tree
/// has the shape, else fails naming each difference.
pub fn check(root: &Path) -> Result<()> {
    let path = root.join(SHAPE_SOURCE);
    let src = std::fs::read_to_string(&path)
        .with_context(|| format!("self-ingest-shape: cannot read {}", path.display()))?;
    let shape = parse(&src)?;
    let problems = problems(root, &shape)?;
    if problems.is_empty() {
        println!(
            "self-ingest-shape: the tree holds the {} paths {SHAPE_SOURCE} names, and no {IGNORE_FILE} \
             pattern, skip-list folder, dot-named part or SSH key name leaves out Rust of {}",
            shape
                .excluded
                .iter()
                .filter(|p| !shape.local_only.contains(p))
                .count()
                + shape.included_rust.len(),
            shape.app_crates.join(" or ")
        );
        return Ok(());
    }
    bail!(
        "self-ingest-shape: {} problem(s):\n  {}\nThe self-ingest test builds its scratch tree from \
         the lists in {SHAPE_SOURCE}: change them with the tree, or fix the tree or its {IGNORE_FILE}.",
        problems.len(),
        problems.join("\n  ")
    )
}

/// The lists of the test file `src`.
fn parse(src: &str) -> Result<Shape> {
    Ok(Shape {
        excluded: list(src, "EXCLUDED")?,
        local_only: list(src, "LOCAL_ONLY")?,
        app_crates: list(src, "APP_CRATES")?,
        included_rust: list(src, "INCLUDED_RUST")?,
        skipped_dirs: list(src, "SKIPPED_DIRS")?,
        key_names: list(src, "KEY_NAMES")?,
    })
}

/// The string literals of `const NAME: &[&str] = &[...];` in `src`. The list
/// ends at the first `]` outside a literal. Anything else inside the brackets
/// but commas and white space is refused, and so is an entry given twice, so a
/// list this parse cannot read fails rather than shrinks.
fn list(src: &str, name: &str) -> Result<Vec<String>> {
    let head = format!("const {name}: &[&str] = &[");
    let mut found = src.match_indices(&head);
    let Some((at, _)) = found.next() else {
        bail!("self-ingest-shape: {SHAPE_SOURCE} declares no `{head}`");
    };
    if found.next().is_some() {
        bail!("self-ingest-shape: {SHAPE_SOURCE} declares `{name}` twice");
    }
    let body = &src[at + head.len()..];
    let mut in_literal = false;
    let mut end = None;
    for (i, c) in body.char_indices() {
        match c {
            '"' => in_literal = !in_literal,
            ']' if !in_literal => {
                end = Some(i);
                break;
            }
            _ => {}
        }
    }
    let Some(end) = end.filter(|e| body[e + 1..].starts_with(';')) else {
        bail!("self-ingest-shape: `{name}` in {SHAPE_SOURCE} is not closed");
    };
    let mut out: Vec<String> = Vec::new();
    for (i, piece) in body[..end].split('"').enumerate() {
        if i % 2 == 1 {
            if piece.contains('\\') {
                bail!("self-ingest-shape: `{name}` holds an escape in {piece:?}");
            }
            if out.iter().any(|p| p == piece) {
                bail!("self-ingest-shape: `{name}` in {SHAPE_SOURCE} holds {piece:?} twice");
            }
            out.push(piece.to_owned());
        } else if !piece.chars().all(|c| c == ',' || c.is_whitespace()) {
            bail!(
                "self-ingest-shape: `{name}` in {SHAPE_SOURCE} holds {:?}, not only string literals",
                piece.trim()
            );
        }
    }
    if out.is_empty() {
        bail!("self-ingest-shape: `{name}` in {SHAPE_SOURCE} is empty");
    }
    Ok(out)
}

/// Each way the tree at `root` differs from `shape`.
fn problems(root: &Path, shape: &Shape) -> Result<Vec<String>> {
    let tracked = git_paths(root, &["ls-files", "-z"])?;
    let mut out = Vec::new();
    for local in &shape.local_only {
        if !shape.excluded.contains(local) {
            out.push(format!("`{local}` is local only, yet not excluded"));
        }
    }
    for rust in &shape.included_rust {
        if !rust.ends_with(".rs")
            || !shape
                .app_crates
                .iter()
                .any(|c| rust.starts_with(c.as_str()))
        {
            out.push(format!("`{rust}` is not Rust of an app crate"));
        }
    }
    let named = shape
        .excluded
        .iter()
        .filter(|p| !shape.local_only.contains(p))
        .chain(&shape.app_crates)
        .chain(&shape.included_rust);
    for path in named {
        let held = match path.strip_suffix('/') {
            Some(_) => tracked.iter().any(|t| t.starts_with(path.as_str())),
            None => tracked.contains(path),
        };
        if !held {
            let kind = if path.ends_with('/') {
                "folder"
            } else {
                "file"
            };
            out.push(format!("`{path}` is no tracked {kind}"));
        }
    }
    // Git refuses an exclude file that is not there; with none, nothing is
    // left out.
    if root.join(IGNORE_FILE).is_file() {
        let exclude_from = format!("--exclude-from={IGNORE_FILE}");
        let mut args = vec![
            "ls-files",
            "-z",
            "--cached",
            "--ignored",
            exclude_from.as_str(),
            "--",
        ];
        args.extend(shape.app_crates.iter().map(String::as_str));
        for path in git_paths(root, &args)? {
            if path.ends_with(".rs") {
                out.push(format!(
                    "`{path}` is Rust of an app crate, yet the {IGNORE_FILE} leaves it out of a self-ingest"
                ));
            }
        }
    }
    let app_rust = tracked.iter().filter(|t| {
        t.ends_with(".rs") && shape.app_crates.iter().any(|c| t.starts_with(c.as_str()))
    });
    for path in app_rust {
        if let Some(why) = left_out_by_path(path, shape) {
            out.push(format!(
                "`{path}` is Rust of an app crate, yet {why} leaves it out of a self-ingest"
            ));
        }
    }
    Ok(out)
}

/// What leaves `path` out of a self-ingest by its path alone, as the ingest
/// judges it: a skip-list folder above it, then a dot-named part, then an SSH
/// key name.
fn left_out_by_path(path: &str, shape: &Shape) -> Option<String> {
    let parts: Vec<&str> = path.split('/').collect();
    let (name, folders) = parts.split_last()?;
    if let Some(dir) = folders
        .iter()
        .find(|f| shape.skipped_dirs.iter().any(|d| d == *f))
    {
        return Some(format!("the skip-list folder `{dir}`"));
    }
    if let Some(dot) = parts.iter().find(|p| p.starts_with('.')) {
        return Some(format!("the dot-named part `{dot}`"));
    }
    let lower = name.to_ascii_lowercase();
    shape
        .key_names
        .iter()
        .find(|k| {
            lower
                .strip_prefix(k.as_str())
                .is_some_and(|rest| rest.starts_with('.'))
        })
        .map(|k| format!("the SSH key name `{k}`"))
}

/// The NUL-separated paths `git args` prints in `root`.
fn git_paths(root: &Path, args: &[&str]) -> Result<Vec<String>> {
    let out = Command::new("git")
        .args(args)
        .current_dir(root)
        .output()
        .with_context(|| format!("self-ingest-shape: cannot run git {}", args.join(" ")))?;
    if !out.status.success() {
        bail!(
            "self-ingest-shape: git {} in {}: {}",
            args.join(" "),
            root.display(),
            String::from_utf8_lossy(&out.stderr).trim()
        );
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .split('\0')
        .filter(|p| !p.is_empty())
        .map(str::to_owned)
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A test file declaring the four lists, in the forms rustfmt writes.
    const SOURCE: &str = r#"
const EXCLUDED: &[&str] = &[
    "gen/",
    "data.json",
];
const LOCAL_ONLY: &[&str] = &["gen/"];
const APP_CRATES: &[&str] = &["app/"];
const INCLUDED_RUST: &[&str] = &["app/src/lib.rs", "app/build.rs"];
const SKIPPED_DIRS: &[&str] = &["build", ".cache"];
const KEY_NAMES: &[&str] = &["id_rsa"];
"#;

    /// A scratch repository holding `files`, each added to git's index.
    fn repo(files: &[(&str, &str)]) -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        for (path, body) in files {
            let to = dir.path().join(path);
            std::fs::create_dir_all(to.parent().unwrap()).unwrap();
            std::fs::write(to, body).unwrap();
        }
        for args in [&["init", "-q", "-b", "main"][..], &["add", "-f", "-A"]] {
            let ok = Command::new("git")
                .args(args)
                .current_dir(dir.path())
                .status()
                .unwrap()
                .success();
            assert!(ok, "git {args:?}");
        }
        dir
    }

    fn shape() -> Shape {
        parse(SOURCE).unwrap()
    }

    #[test]
    fn the_lists_parse_in_both_forms_rustfmt_writes() {
        assert_eq!(
            shape(),
            Shape {
                excluded: vec!["gen/".into(), "data.json".into()],
                local_only: vec!["gen/".into()],
                app_crates: vec!["app/".into()],
                included_rust: vec!["app/src/lib.rs".into(), "app/build.rs".into()],
                skipped_dirs: vec!["build".into(), ".cache".into()],
                key_names: vec!["id_rsa".into()],
            }
        );
    }

    /// A list the parse would read short, or not at all, is refused.
    #[test]
    fn a_list_the_parse_cannot_read_whole_is_refused() {
        for (case, src, want) in [
            (
                "a comment inside",
                "const EXCLUDED: &[&str] = &[\n    // why\n    \"a\",\n];",
                "not only string literals",
            ),
            ("empty", "const EXCLUDED: &[&str] = &[];", "is empty"),
            (
                "an odd quote",
                "const EXCLUDED: &[&str] = &[\"x];",
                "is not closed",
            ),
            (
                "no semicolon after the bracket",
                "const EXCLUDED: &[&str] = &[\"x\"]",
                "is not closed",
            ),
            (
                "an entry twice",
                "const EXCLUDED: &[&str] = &[\"a\", \"b\", \"a\"];",
                "holds \"a\" twice",
            ),
            ("missing", "const OTHER: &[&str] = &[\"a\"];", "declares no"),
            (
                "twice",
                "const EXCLUDED: &[&str] = &[\"a\"];\nconst EXCLUDED: &[&str] = &[\"b\"];",
                "twice",
            ),
        ] {
            let err = list(src, "EXCLUDED").unwrap_err().to_string();
            assert!(err.contains(want), "{case}: {err}");
        }
    }

    /// A `]` or `];` inside a literal does not end the list.
    #[test]
    fn a_bracket_inside_a_literal_is_part_of_it() {
        assert_eq!(
            list(r#"const EXCLUDED: &[&str] = &["x];", "y]"];"#, "EXCLUDED").unwrap(),
            ["x];", "y]"]
        );
    }

    /// The self-ingest test's own lists parse, so the check reads the shape the test builds.
    #[test]
    fn the_self_ingest_test_declares_lists_this_check_reads() {
        let root = Path::new(env!("CARGO_MANIFEST_DIR")).parent().unwrap();
        let src = std::fs::read_to_string(root.join(SHAPE_SOURCE)).unwrap();
        let shape = parse(&src).unwrap();
        assert!(
            shape
                .excluded
                .contains(&"app/src/settings/licences.json".to_owned())
        );
        assert!(shape.local_only.iter().all(|p| shape.excluded.contains(p)));
        assert!(shape.app_crates.contains(&"app/src-tauri/".to_owned()));
        assert!(shape.skipped_dirs.contains(&"build".to_owned()));
        assert!(shape.key_names.contains(&"id_rsa".to_owned()));
    }

    #[test]
    fn a_tree_with_the_shape_passes() {
        let dir = repo(&[
            ("data.json", "{}"),
            ("app/src/lib.rs", ""),
            ("app/build.rs", ""),
            (IGNORE_FILE, "gen/\ndata.json\n"),
            // A general-purpose `.ignore` leaves nothing out of an ingest.
            ("app/src/.ignore", "lib.rs\n"),
        ]);
        assert_eq!(
            problems(dir.path(), &shape()).unwrap(),
            Vec::<String>::new()
        );
    }

    #[test]
    fn a_missing_path_fails_naming_it() {
        let dir = repo(&[("data.json", "{}"), ("app/src/lib.rs", "")]);
        assert_eq!(
            problems(dir.path(), &shape()).unwrap(),
            ["`app/build.rs` is no tracked file"]
        );
    }

    /// A folder the shape names must be one: a file of that name is not it.
    #[test]
    fn a_file_where_a_folder_is_named_fails() {
        let mut s = shape();
        s.local_only.clear();
        let dir = repo(&[
            ("gen", ""),
            ("data.json", "{}"),
            ("app/src/lib.rs", ""),
            ("app/build.rs", ""),
        ]);
        assert_eq!(
            problems(dir.path(), &s).unwrap(),
            ["`gen/` is no tracked folder"]
        );
    }

    /// An ingest ignore pattern that leaves out Rust of an app crate fails,
    /// naming the file; patterns are relative to the root.
    #[test]
    fn an_ignored_app_rust_file_fails_naming_it() {
        let dir = repo(&[
            ("data.json", "{}"),
            ("app/src/lib.rs", ""),
            ("app/build.rs", ""),
            ("app/src/extra.rs", ""),
            ("app/src/extra_two.rs", ""),
            (IGNORE_FILE, "app/src/extra.rs\n/extra_two.rs\n"),
        ]);
        assert_eq!(
            problems(dir.path(), &shape()).unwrap(),
            [
                "`app/src/extra.rs` is Rust of an app crate, yet the .hylla/ingest-ignore leaves it out of a self-ingest"
            ]
        );
    }

    /// Rust of an app crate that the ingest leaves out by its path alone
    /// fails, naming the path and the part of it that leaves it out; a name
    /// that only looks like one passes.
    #[test]
    fn app_rust_left_out_by_its_path_fails_naming_the_part() {
        let base = [
            ("data.json", "{}"),
            ("app/src/lib.rs", ""),
            ("app/build.rs", ""),
            ("app/src/building/mod.rs", ""),
            ("app/src/id_rsa_notes.rs", ""),
            ("target/build/x.rs", ""),
            ("app/src/build/notes.md", ""),
        ];
        assert_eq!(
            problems(repo(&base).path(), &shape()).unwrap(),
            Vec::<String>::new(),
            "look-alikes, Rust outside the app crates and other files pass"
        );
        for (path, part) in [
            (
                "app/src-tauri/src/build/mod.rs",
                "the skip-list folder `build`",
            ),
            (
                "app/src-tauri/src/.cache/x.rs",
                "the skip-list folder `.cache`",
            ),
            (
                "app/src-tauri/src/.hidden/x.rs",
                "the dot-named part `.hidden`",
            ),
            ("app/src/.x.rs", "the dot-named part `.x.rs`"),
            ("app/src/ID_RSA.rs", "the SSH key name `id_rsa`"),
            ("app/src/id_rsa.old.rs", "the SSH key name `id_rsa`"),
        ] {
            let mut files = base.to_vec();
            files.push((path, ""));
            assert_eq!(
                problems(repo(&files).path(), &shape()).unwrap(),
                [format!(
                    "`{path}` is Rust of an app crate, yet {part} leaves it out of a self-ingest"
                )],
                "{path}"
            );
        }
    }
}
