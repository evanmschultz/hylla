//! The real tree still has the shape `hylla-ingest`'s self-ingest test builds.
//!
//! That test, `SHAPE_SOURCE`, ingests a scratch repository that holds one
//! small file at each path its lists name, under the repository's own
//! `.ignore`. It reads nothing else of the tree, so it proves what the
//! declaration does to those paths only. This check proves the rest on the real
//! tree: each listed path is still tracked as the kind it names (a trailing `/`
//! names a folder), apart from the ones the test calls local only, and no
//! tracked Rust file of the app crates is left out by any `.ignore`. Git
//! answers that with `ls-files --ignored --exclude-per-directory=.ignore`, the
//! same gitignore rules the ingest applies to its branch.
//!
//! The lists are parsed out of the test file, so there is one copy of them.
//!
//! It is a lint check rather than a test of one crate, so a change anywhere
//! that breaks the shape fails: the lint job runs for every change that is not
//! prose.

use std::path::Path;
use std::process::Command;

use anyhow::{Context, Result, bail};

/// The self-ingest test, which declares the shape.
const SHAPE_SOURCE: &str = "crates/hylla-ingest/tests/it/self_ingest_declaration.rs";

/// The ignore file the ingest honours in every folder.
const IGNORE_FILE: &str = ".ignore";

/// The test's four lists.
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
             leaves out Rust of {}",
            shape.excluded.len() - shape.local_only.len() + shape.included_rust.len(),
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
    })
}

/// The string literals of `const NAME: &[&str] = &[...];` in `src`. Anything
/// else inside the brackets but commas and white space is refused, so a list
/// this parse cannot read fails rather than shrinks.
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
    let end = body
        .find("];")
        .with_context(|| format!("self-ingest-shape: `{name}` in {SHAPE_SOURCE} is not closed"))?;
    let mut out = Vec::new();
    for (i, piece) in body[..end].split('"').enumerate() {
        if i % 2 == 1 {
            if piece.contains('\\') {
                bail!("self-ingest-shape: `{name}` holds an escape in {piece:?}");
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
    let per_directory = format!("--exclude-per-directory={IGNORE_FILE}");
    let mut args = vec![
        "ls-files",
        "-z",
        "--cached",
        "--ignored",
        per_directory.as_str(),
        "--",
    ];
    args.extend(shape.app_crates.iter().map(String::as_str));
    for path in git_paths(root, &args)? {
        if path.ends_with(".rs") {
            out.push(format!(
                "`{path}` is Rust of an app crate, yet an {IGNORE_FILE} leaves it out of a self-ingest"
            ));
        }
    }
    Ok(out)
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
    }

    #[test]
    fn a_tree_with_the_shape_passes() {
        let dir = repo(&[
            ("data.json", "{}"),
            ("app/src/lib.rs", ""),
            ("app/build.rs", ""),
            (".ignore", "gen/\ndata.json\n"),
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

    /// An ignore file anywhere that leaves out Rust of an app crate fails, naming the file.
    #[test]
    fn an_ignored_app_rust_file_fails_naming_it() {
        let dir = repo(&[
            ("data.json", "{}"),
            ("app/src/lib.rs", ""),
            ("app/build.rs", ""),
            ("app/src/extra.rs", ""),
            ("app/src/.ignore", "extra.rs\n"),
        ]);
        assert_eq!(
            problems(dir.path(), &shape()).unwrap(),
            [
                "`app/src/extra.rs` is Rust of an app crate, yet an .ignore leaves it out of a self-ingest"
            ]
        );
    }
}
