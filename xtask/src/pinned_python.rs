//! The pinned CPython the lint job's guard suites run under, which xtask finds itself.
//!
//! The rule: each folder on PATH in order, trying `python<minor>` before `python3` there, then the
//! known install places in order. The first candidate whose own report of its version equals
//! [`PYTHON_PIN`] exactly wins. What runs is the interpreter that candidate names as its
//! `sys.executable`, so a version shim that picks by folder cannot start another one later.
//! `python<minor>` comes first in each folder because no such name is the system's `python3`
//! stub, which can open an install dialog. That lowers the chance of asking the stub; it does not
//! remove it, since `/usr/bin/python3` on PATH is still asked when nothing before it is the pin.
//! The child's PATH then starts with a folder whose `python3` is that interpreter, so a bare
//! `python3` in a lint step runs the pin too.

use std::collections::BTreeSet;
use std::ffi::{OsStr, OsString};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::OnceLock;

use crate::ci_job::{PYTHON_PIN, is_executable};

/// What a candidate is asked: its version on the first line, the interpreter that answers on the
/// second. `-I` keeps the user's site folder and environment out of the answer.
const REPORT_ARGS: [&str; 3] = [
    "-I",
    "-c",
    "import sys, platform; print(platform.python_version()); print(sys.executable)",
];

/// The pinned interpreter and the `PATH` its child gets.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Pinned {
    /// The interpreter itself, as it names its `sys.executable`.
    pub program: PathBuf,
    /// The child's `PATH` with the interpreter's folder first, or `None` when the first `python3`
    /// on PATH already is that interpreter.
    pub path: Option<OsString>,
}

/// `3.14` of the pin `3.14.10`.
fn minor(pin: &str) -> &str {
    pin.rsplit_once('.').map_or(pin, |(minor, _)| minor)
}

/// Where CPython's installers put the pin's `python3`, in the order they are tried after PATH:
/// Homebrew on Apple silicon, Homebrew on Intel, then the python.org installer.
pub(crate) fn known_places(pin: &str) -> Vec<PathBuf> {
    let minor = minor(pin);
    [
        format!("/opt/homebrew/opt/python@{minor}/libexec/bin/python3"),
        format!("/usr/local/opt/python@{minor}/libexec/bin/python3"),
        format!("/Library/Frameworks/Python.framework/Versions/{minor}/bin/python3"),
    ]
    .map(PathBuf::from)
    .to_vec()
}

/// The folders of `path` in order. An empty entry means the working folder to a shell, so it is
/// never searched and never handed on.
fn dirs(path: Option<&OsStr>) -> Vec<PathBuf> {
    path.map(|p| {
        std::env::split_paths(p)
            .filter(|d| !d.as_os_str().is_empty())
            .collect()
    })
    .unwrap_or_default()
}

/// Every candidate in the order it is tried.
fn candidates(pin: &str, path: Option<&OsStr>, known: &[PathBuf]) -> Vec<PathBuf> {
    let names = [format!("python{}", minor(pin)), "python3".to_owned()];
    dirs(path)
        .into_iter()
        .flat_map(|dir| names.iter().map(move |name| dir.join(name)))
        .chain(known.iter().cloned())
        .collect()
}

/// The interpreter a candidate's report names, when the version it reports is `pin` exactly: a
/// prefix such as `3.14.1` of `3.14.10`, or `3.14.100`, is another version.
pub(crate) fn read_report(stdout: &[u8], pin: &str) -> Option<PathBuf> {
    let text = std::str::from_utf8(stdout).ok()?;
    let mut lines = text.lines();
    let version = lines.next()?.trim();
    let program = PathBuf::from(lines.next()?.trim());
    (version == pin && program.is_absolute()).then_some(program)
}

/// The first candidate `ask` finds to be `pin` and the interpreter it reports, trying each folder
/// of `path` and then each of `known` ([`candidates`]), or the refusal that names every place
/// and the fix. `ask` gives the interpreter a candidate reports when its version is the pin. A
/// candidate that is no executable file is skipped, and one file reached by two names is asked
/// once.
pub(crate) fn find(
    pin: &str,
    path: Option<&OsStr>,
    known: &[PathBuf],
    ask: &mut dyn FnMut(&Path) -> Option<PathBuf>,
) -> Result<(PathBuf, PathBuf), String> {
    let mut asked = Vec::new();
    let mut seen = BTreeSet::new();
    for candidate in candidates(pin, path, known) {
        if !is_executable(&candidate) {
            continue;
        }
        let file = candidate
            .canonicalize()
            .unwrap_or_else(|_| candidate.clone());
        if !seen.insert(file) {
            continue;
        }
        if let Some(program) = ask(&candidate) {
            return Ok((candidate, program));
        }
        asked.push(candidate);
    }
    Err(refusal(pin, &asked, known))
}

/// Why no interpreter is the pin, with every place looked at and the fix.
fn refusal(pin: &str, asked: &[PathBuf], known: &[PathBuf]) -> String {
    let minor = minor(pin);
    let list = |paths: &[PathBuf]| {
        paths
            .iter()
            .map(|p| p.display().to_string())
            .collect::<Vec<_>>()
            .join(", ")
    };
    let asked = if asked.is_empty() {
        "none".to_owned()
    } else {
        list(asked)
    };
    format!(
        "no CPython {pin} found. Looked in each PATH folder for python{minor} and python3, then \
         at {}. Asked and not {pin}: {asked}. Fix: install CPython {pin} (the python.org \
         installer, which puts /usr/local/bin/python{minor} on PATH, or Homebrew python@{minor} \
         when it is at {pin}). The lint job's guard suites, gate-stamp, the gate's inputs and doctor \
         need it.",
        list(known)
    )
}

/// Asks `candidate` for its report through `output`, started in `root`, the folder the lint steps
/// run in, so a shim that picks by folder answers as it would for them.
pub(crate) fn ask_with(
    candidate: &Path,
    root: &Path,
    pin: &str,
    output: &mut dyn FnMut(&mut Command) -> io::Result<Output>,
) -> Option<PathBuf> {
    let out = output(
        Command::new(candidate)
            .args(REPORT_ARGS)
            .current_dir(root)
            .stdin(Stdio::null())
            .stderr(Stdio::null()),
    )
    .ok()?;
    if !out.status.success() {
        return None;
    }
    read_report(&out.stdout, pin)
}

/// The folders that may hold a `python3` that is `program`, in the order they are tried: the
/// matched candidate's, `program`'s own, then each known place's. Homebrew's `sys.executable`
/// sits in a folder with no `python3`; its known place's folder has one.
pub(crate) fn python3_folders(candidate: &Path, program: &Path, known: &[PathBuf]) -> Vec<PathBuf> {
    [candidate, program]
        .into_iter()
        .chain(known.iter().map(PathBuf::as_path))
        .filter_map(Path::parent)
        .map(Path::to_path_buf)
        .collect()
}

/// The child's `PATH` for `program`: `None`, the inherited one, when its first `python3` already
/// is `program`. Otherwise the first of `folders` whose `python3` is `program` goes in front of
/// the folders of `path`, so the first `python3` on the new PATH is `program`. With no such
/// folder, or one that cannot be one entry of a PATH (it holds the separator), it is refused.
pub(crate) fn child_path(
    program: &Path,
    folders: &[PathBuf],
    path: Option<&OsStr>,
) -> Result<Option<OsString>, String> {
    let python3_is_program = |dir: &Path| {
        let python3 = dir.join("python3");
        is_executable(&python3) && same_file(&python3, program)
    };
    let dirs = dirs(path);
    let first = dirs.iter().find(|dir| is_executable(&dir.join("python3")));
    if first.is_some_and(|dir| python3_is_program(dir)) {
        return Ok(None);
    }
    let Some(folder) = folders.iter().find(|dir| python3_is_program(dir)) else {
        let looked = folders
            .iter()
            .map(|d| d.display().to_string())
            .collect::<Vec<_>>()
            .join(", ");
        return Err(format!(
            "no folder holds a python3 that is {}, so a bare python3 in a lint step would run \
             another interpreter. Looked in: {looked}. Fix: install CPython {PYTHON_PIN} with its \
             own python3 in one of those folders (Homebrew's python@{} puts it in libexec/bin).",
            program.display(),
            minor(PYTHON_PIN)
        ));
    };
    std::env::join_paths(std::iter::once(folder.clone()).chain(dirs))
        .map(Some)
        .map_err(|e| {
            format!(
                "cannot put {} first on the PATH of the lint steps: {e}",
                folder.display()
            )
        })
}

fn same_file(a: &Path, b: &Path) -> bool {
    matches!((a.canonicalize(), b.canonicalize()), (Ok(a), Ok(b)) if a == b)
}

/// The pinned interpreter for the lint steps, found once in this process from its own PATH and
/// asked in `root`, or the refusal [`find`] or [`child_path`] gives. One job's steps all run the
/// same one. The first `root` is the only one asked: a later call with another root gets the same
/// answer, so every caller passes the checkout xtask runs in.
pub(crate) fn pinned(root: &Path) -> Result<&'static Pinned, String> {
    static FOUND: OnceLock<Result<Pinned, String>> = OnceLock::new();
    FOUND
        .get_or_init(|| {
            let path = std::env::var_os("PATH");
            let mut output = Command::output;
            let known = known_places(PYTHON_PIN);
            let (candidate, program) =
                find(PYTHON_PIN, path.as_deref(), &known, &mut |candidate| {
                    ask_with(candidate, root, PYTHON_PIN, &mut output)
                })?;
            let folders = python3_folders(&candidate, &program, &known);
            let path = child_path(&program, &folders, path.as_deref())?;
            Ok(Pinned { program, path })
        })
        .as_ref()
        .map_err(Clone::clone)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::collections::BTreeMap;
    use std::os::unix::fs::PermissionsExt;
    use std::os::unix::process::ExitStatusExt;

    use super::*;

    const PIN: &str = "3.14.10";

    /// An executable file at `dir/name`, so a candidate there counts as present.
    fn exe(dir: &Path, name: &str) -> PathBuf {
        std::fs::create_dir_all(dir).unwrap();
        let p = dir.join(name);
        std::fs::write(&p, "").unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    fn path_of(dirs: &[&Path]) -> OsString {
        std::env::join_paths(dirs).unwrap()
    }

    /// An asker that answers each candidate as `answers` says and records the order it was
    /// asked in.
    struct Asker {
        answers: BTreeMap<PathBuf, PathBuf>,
        asked: RefCell<Vec<PathBuf>>,
    }

    impl Asker {
        fn new(answers: &[(&Path, &str)]) -> Self {
            Self {
                answers: answers
                    .iter()
                    .map(|(c, e)| (c.to_path_buf(), PathBuf::from(e)))
                    .collect(),
                asked: RefCell::new(Vec::new()),
            }
        }

        fn find(&self, path: Option<&OsStr>, known: &[PathBuf]) -> Result<PathBuf, String> {
            find(PIN, path, known, &mut |c| {
                self.asked.borrow_mut().push(c.to_path_buf());
                self.answers.get(c).cloned()
            })
            .map(|(_, program)| program)
        }
    }

    #[test]
    fn an_earlier_python3_of_another_version_is_skipped_and_a_later_pin_wins() {
        let tmp = tempfile::tempdir().unwrap();
        let old = exe(&tmp.path().join("old"), "python3");
        let new = exe(&tmp.path().join("new"), "python3");
        // Only `new` reports the pin; `old` reports 3.14.9, which the asker refuses.
        let asker = Asker::new(&[(&new, "/real/bin/python3.14")]);
        let path = path_of(&[&tmp.path().join("old"), &tmp.path().join("new")]);
        assert_eq!(
            asker.find(Some(&path), &[]),
            Ok(PathBuf::from("/real/bin/python3.14"))
        );
        assert_eq!(asker.asked.into_inner(), [old, new]);
    }

    #[test]
    fn the_first_match_on_path_beats_a_known_place() {
        let tmp = tempfile::tempdir().unwrap();
        let on_path = exe(&tmp.path().join("bin"), "python3");
        let known = exe(&tmp.path().join("known"), "python3");
        let asker = Asker::new(&[(&on_path, "/from/path"), (&known, "/from/known")]);
        let path = path_of(&[&tmp.path().join("bin")]);
        assert_eq!(
            asker.find(Some(&path), std::slice::from_ref(&known)),
            Ok(PathBuf::from("/from/path"))
        );
    }

    #[test]
    fn with_no_match_on_path_a_known_place_is_used_in_order() {
        let tmp = tempfile::tempdir().unwrap();
        let first = tmp.path().join("gone/python3");
        let second = exe(&tmp.path().join("known"), "python3");
        let asker = Asker::new(&[(&second, "/from/known")]);
        for path in [None, Some(path_of(&[&tmp.path().join("empty")]))] {
            assert_eq!(
                asker.find(path.as_deref(), &[first.clone(), second.clone()]),
                Ok(PathBuf::from("/from/known"))
            );
        }
    }

    #[test]
    fn with_no_match_anywhere_the_refusal_names_the_pin_the_places_and_the_fix() {
        let tmp = tempfile::tempdir().unwrap();
        let other = exe(&tmp.path().join("bin"), "python3");
        let known = tmp.path().join("known/python3");
        let path = path_of(&[&tmp.path().join("bin")]);
        let why = Asker::new(&[])
            .find(Some(&path), std::slice::from_ref(&known))
            .unwrap_err();
        for want in [
            "CPython 3.14.10",
            &other.display().to_string(),
            &known.display().to_string(),
            "install CPython 3.14.10",
            "python@3.14",
            "lint",
        ] {
            assert!(why.contains(want), "{want}: {why}");
        }
    }

    #[test]
    fn in_each_folder_the_minor_name_is_asked_before_python3_and_one_file_is_asked_once() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("bin");
        let minor = exe(&dir, "python3.14");
        std::os::unix::fs::symlink(&minor, dir.join("python3")).unwrap();
        let path = path_of(&[&dir, &dir]);
        let asker = Asker::new(&[]);
        assert!(asker.find(Some(&path), &[]).is_err());
        assert_eq!(asker.asked.into_inner(), [minor]);
    }

    #[test]
    fn only_an_exact_version_with_an_absolute_interpreter_is_the_pin() {
        let read = |text: &str| read_report(text.as_bytes(), PIN);
        assert_eq!(
            read("3.14.10\n/opt/x/bin/python3.14\n"),
            Some(PathBuf::from("/opt/x/bin/python3.14"))
        );
        for refused in [
            "3.14.100\n/opt/x/bin/python3.14\n",
            "3.14.1\n/opt/x/bin/python3.14\n",
            "3.14.9\n/opt/x/bin/python3.14\n",
            "Python 3.14.10\n/opt/x/bin/python3.14\n",
            "3.14.10\nbin/python3.14\n",
            "3.14.10\n\n",
            "3.14.10\n",
            "",
        ] {
            assert_eq!(read(refused), None, "{refused:?}");
        }
    }

    #[test]
    fn a_candidate_is_asked_in_the_lint_steps_folder_with_the_report_arguments() {
        let root = Path::new("/the/checkout");
        let mut seen = Vec::new();
        let mut output = |c: &mut Command| {
            seen.push((
                c.get_program().to_owned(),
                c.get_args().map(OsStr::to_owned).collect::<Vec<_>>(),
                c.get_current_dir().map(Path::to_path_buf),
            ));
            Ok(Output {
                status: std::process::ExitStatus::from_raw(0),
                stdout: b"3.14.10\n/real/python3.14\n".to_vec(),
                stderr: Vec::new(),
            })
        };
        let found = ask_with(Path::new("/bin/python3"), root, PIN, &mut output);
        assert_eq!(found, Some(PathBuf::from("/real/python3.14")));
        assert_eq!(seen.len(), 1);
        assert_eq!(seen[0].0, "/bin/python3");
        assert_eq!(seen[0].1, REPORT_ARGS.map(OsString::from));
        assert_eq!(seen[0].2.as_deref(), Some(root));
    }

    #[test]
    fn a_failed_report_is_no_pin() {
        let mut output = |_: &mut Command| {
            Ok(Output {
                status: std::process::ExitStatus::from_raw(1 << 8),
                stdout: b"3.14.10\n/real/python3.14\n".to_vec(),
                stderr: Vec::new(),
            })
        };
        assert_eq!(
            ask_with(Path::new("/bin/python3"), Path::new("/"), PIN, &mut output),
            None
        );
        let mut missing = |_: &mut Command| Err(io::Error::from(io::ErrorKind::NotFound));
        assert_eq!(
            ask_with(Path::new("/bin/python3"), Path::new("/"), PIN, &mut missing),
            None
        );
    }

    #[test]
    fn the_childs_path_puts_a_folder_whose_python3_is_the_pin_first_unless_python3_already_is_it() {
        let tmp = tempfile::tempdir().unwrap();
        let pin_dir = tmp.path().join("pin");
        let program = exe(&pin_dir, "python3");
        let other = tmp.path().join("other");
        exe(&other, "python3");
        let none = tmp.path().join("none");
        let folders = [pin_dir.clone()];
        // Already first: PATH is left as it is.
        let path = path_of(&[&none, &pin_dir, &other]);
        assert_eq!(child_path(&program, &folders, Some(&path)), Ok(None));
        // Another python3 first: the pin's folder goes in front, the rest kept in order.
        let path = path_of(&[&other, &pin_dir]);
        assert_eq!(
            child_path(&program, &folders, Some(&path)),
            Ok(Some(path_of(&[&pin_dir, &other, &pin_dir])))
        );
        // No PATH: the pin's folder alone.
        assert_eq!(
            child_path(&program, &folders, None),
            Ok(Some(path_of(&[&pin_dir])))
        );
        // An empty entry, the working folder to a shell, is never handed on.
        let mut with_empty = OsString::from(":");
        with_empty.push(other.as_os_str());
        assert_eq!(
            child_path(&program, &folders, Some(&with_empty)),
            Ok(Some(path_of(&[&pin_dir, &other])))
        );
    }

    /// The first `python3` on a PATH, as a shell would find it.
    fn first_python3(path: &OsStr) -> Option<PathBuf> {
        std::env::split_paths(path)
            .map(|d| d.join("python3"))
            .find(|p| is_executable(p))
    }

    #[test]
    fn when_the_interpreters_folder_has_no_python3_a_known_places_folder_whose_python3_is_it_goes_first()
     {
        // Homebrew's shape: `sys.executable` is `opt/python@3.14/bin/python3.14` in a folder with
        // no `python3`, and `libexec/bin/python3` links to it.
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a");
        let program = exe(&a, "python3.14");
        let b = tmp.path().join("b");
        std::fs::create_dir_all(&b).unwrap();
        std::os::unix::fs::symlink(&program, b.join("python3")).unwrap();
        let other = tmp.path().join("other");
        let other_python3 = exe(&other, "python3");
        let candidate = other.join("python3.14");
        let folders = python3_folders(&candidate, &program, &[b.join("python3")]);
        assert_eq!(folders, [other.clone(), a.clone(), b.clone()]);
        let path = path_of(&[&other, &a]);
        assert_eq!(first_python3(&path), Some(other_python3));
        let child = child_path(&program, &folders, Some(&path))
            .unwrap()
            .unwrap();
        assert_eq!(child, path_of(&[&b, &other, &a]));
        assert!(same_file(&first_python3(&child).unwrap(), &program));
    }

    #[test]
    fn with_no_folder_whose_python3_is_the_interpreter_the_childs_path_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let a = tmp.path().join("a");
        let program = exe(&a, "python3.14");
        let other = tmp.path().join("other");
        exe(&other, "python3");
        let gone = tmp.path().join("gone");
        let path = path_of(&[&other]);
        let why = child_path(
            &program,
            &[a.clone(), other.clone(), gone.clone()],
            Some(&path),
        )
        .unwrap_err();
        for want in [
            &program.display().to_string(),
            &a.display().to_string(),
            &gone.display().to_string(),
            "install CPython 3.14.10",
        ] {
            assert!(why.contains(want), "{want}: {why}");
        }
    }

    #[test]
    fn find_gives_the_matched_candidate_beside_the_interpreter_it_reports() {
        let tmp = tempfile::tempdir().unwrap();
        let candidate = exe(&tmp.path().join("bin"), "python3.14");
        let path = path_of(&[&tmp.path().join("bin")]);
        let found = find(PIN, Some(&path), &[], &mut |c| {
            (c == candidate).then(|| PathBuf::from("/real/python3.14"))
        });
        assert_eq!(found, Ok((candidate, PathBuf::from("/real/python3.14"))));
    }

    #[test]
    fn an_interpreter_folder_that_cannot_join_a_path_is_refused() {
        let tmp = tempfile::tempdir().unwrap();
        let odd = tmp.path().join("odd:dir");
        let program = exe(&odd, "python3");
        let why = child_path(&program, std::slice::from_ref(&odd), None).unwrap_err();
        assert!(why.contains("odd:dir"), "{why}");
        assert!(why.contains("cannot put"), "{why}");
    }

    #[test]
    fn the_known_places_are_built_from_the_pin() {
        let places = known_places(PIN);
        assert_eq!(places.len(), 3);
        assert!(
            places.iter().all(|p| p.to_string_lossy().contains("3.14/")
                || p.to_string_lossy().contains("python@3.14/")),
            "{places:?}"
        );
        assert_eq!(
            places[0],
            Path::new("/opt/homebrew/opt/python@3.14/libexec/bin/python3")
        );
    }
}
