//! The guards and the emptying, on a fake volume (case tables) and on a real temporary one.

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsString;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};

use super::*;

const GIB: u64 = 1 << 30;

#[derive(Clone, Debug)]
enum Node {
    Dir,
    File(u64),
    Link(PathBuf),
}

/// An in-memory volume: every path absolute, every parent a folder.
#[derive(Default)]
struct FakeDisk {
    nodes: RefCell<BTreeMap<PathBuf, Node>>,
    /// Folders whose cargo lock a build holds.
    busy: HashSet<PathBuf>,
    /// Paths whose removal fails.
    fail_remove: HashSet<PathBuf>,
    log_fails: bool,
    log: RefCell<String>,
    removed: RefCell<Vec<PathBuf>>,
}

impl FakeDisk {
    fn add(&self, path: &str, node: Node) {
        let path = PathBuf::from(path);
        let mut nodes = self.nodes.borrow_mut();
        for a in path.ancestors().skip(1) {
            nodes.entry(a.to_path_buf()).or_insert(Node::Dir);
        }
        nodes.insert(path, node);
    }
    fn dir(&self, path: &str) {
        self.add(path, Node::Dir);
    }
    fn file(&self, path: &str, bytes: u64) {
        self.add(path, Node::File(bytes));
    }
    fn link(&self, path: &str, to: &str) {
        self.add(path, Node::Link(PathBuf::from(to)));
    }
    fn has(&self, path: &str) -> bool {
        self.nodes.borrow().contains_key(Path::new(path))
    }
    /// `path` with `..` and every link resolved, the last one only when `follow_last`.
    fn resolve(&self, path: &Path, follow_last: bool, depth: u32) -> io::Result<PathBuf> {
        if depth > 8 {
            return Err(io::Error::other("too many links"));
        }
        let parts: Vec<Component<'_>> = path.components().collect();
        let mut cur = PathBuf::from("/");
        for (i, c) in parts.iter().enumerate() {
            match c {
                Component::RootDir | Component::CurDir | Component::Prefix(_) => {}
                Component::ParentDir => {
                    cur.pop();
                }
                Component::Normal(n) => {
                    cur.push(n);
                    let last = i + 1 == parts.len();
                    let to = match self.nodes.borrow().get(&cur) {
                        Some(Node::Link(to)) if follow_last || !last => Some(to.clone()),
                        _ => None,
                    };
                    if let Some(to) = to {
                        cur = self.resolve(&to, true, depth + 1)?;
                    }
                }
            }
        }
        Ok(cur)
    }
}

impl Disk for FakeDisk {
    fn kind(&self, path: &Path) -> io::Result<Kind> {
        let p = self.resolve(path, false, 0)?;
        Ok(match self.nodes.borrow().get(&p) {
            None => Kind::Missing,
            Some(Node::Dir) => Kind::Dir,
            Some(Node::File(_)) => Kind::File,
            Some(Node::Link(_)) => Kind::Link,
        })
    }
    fn canonical(&self, path: &Path) -> io::Result<PathBuf> {
        let p = self.resolve(path, true, 0)?;
        if self.nodes.borrow().contains_key(&p) {
            Ok(p)
        } else {
            Err(io::ErrorKind::NotFound.into())
        }
    }
    fn list(&self, dir: &Path) -> io::Result<Vec<OsString>> {
        let dir = self.resolve(dir, true, 0)?;
        Ok(self
            .nodes
            .borrow()
            .keys()
            .filter(|k| k.parent() == Some(dir.as_path()))
            .filter_map(|k| k.file_name().map(OsString::from))
            .collect())
    }
    fn size(&self, paths: &[PathBuf]) -> io::Result<u64> {
        let nodes = self.nodes.borrow();
        let mut seen = HashSet::new();
        Ok(nodes
            .iter()
            .filter(|(k, _)| paths.iter().any(|p| k.starts_with(p)))
            .filter(|(k, _)| seen.insert((*k).clone()))
            .map(|(_, n)| match n {
                Node::File(b) => *b,
                _ => 0,
            })
            .sum())
    }
    fn remove(&self, path: &Path) -> io::Result<()> {
        if self.fail_remove.contains(path) {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        self.nodes.borrow_mut().retain(|k, _| !k.starts_with(path));
        self.removed.borrow_mut().push(path.to_path_buf());
        Ok(())
    }
    fn hold_locks(
        &self,
        folder: &Path,
        _create: bool,
    ) -> std::result::Result<Vec<fs::File>, Locks> {
        match self
            .busy
            .iter()
            .find(|b| b.starts_with(folder) || folder.starts_with(b))
        {
            Some(b) => Err(Locks::Held(format!(
                "{}/.cargo-lock is locked: a cargo build is using this folder; run again when it ends",
                b.display()
            ))),
            None => Ok(Vec::new()),
        }
    }
    fn append_log(&self, _path: &Path, text: &str) -> io::Result<()> {
        if self.log_fails {
            return Err(io::ErrorKind::PermissionDenied.into());
        }
        let all = format!("{}{text}", self.log.borrow());
        *self.log.borrow_mut() = cut_log(&all, LOG_LIMIT).to_owned();
        Ok(())
    }
}

/// Open files by folder; every other folder is clear.
#[derive(Default)]
struct FakeOpen(HashMap<PathBuf, Open>);

impl OpenCheck for FakeOpen {
    fn check(&self, folder: &Path) -> Open {
        self.0.get(folder).cloned().unwrap_or(Open::Clear)
    }
}

const LANE: &str = "/vol/build/hylla-build-wt-a";
const STRAY: &str = "/vol/gate/other-build";

/// Two roots, with a lane, its sibling, the main checkout's folder, two strays, and every entry
/// the command must refuse.
fn volume() -> (FakeDisk, FakeOpen, Place) {
    let d = FakeDisk {
        busy: HashSet::from([PathBuf::from("/vol/build/hylla-build-wt-busy/debug")]),
        ..FakeDisk::default()
    };
    d.file(&format!("{LANE}/.hylla-build-owner"), 1);
    d.file(&format!("{LANE}/CACHEDIR.TAG"), 1);
    d.file(&format!("{LANE}/.rustc_info.json"), 10);
    d.file(&format!("{LANE}/debug/.cargo-lock"), 0);
    d.file(&format!("{LANE}/debug/deps/a.rlib"), 100);
    d.file(&format!("{LANE}/debug/.fingerprint/a-1/lib-a"), 1);
    d.dir(&format!("{LANE}/debug/build"));
    d.file(&format!("{LANE}/release/.cargo-lock"), 0);
    d.file(&format!("{LANE}/release/deps/r.rlib"), 50);
    d.file(&format!("{LANE}/aarch64-apple-darwin/debug/.cargo-lock"), 0);
    d.file(
        &format!("{LANE}/aarch64-apple-darwin/debug/deps/t.rlib"),
        20,
    );
    d.file(&format!("{LANE}/doc/index.html"), 5);
    d.file(&format!("{LANE}/tmp/t"), 1);
    d.file(&format!("{LANE}/package/p"), 1);
    d.file(&format!("{LANE}/nextest/n"), 1);
    d.file(&format!("{LANE}/flycheck0/f"), 1);
    d.file("/vol/build/hylla-build-wt-a-tauri/debug/deps/s.rlib", 30);
    d.file("/vol/build/hylla-build-main/debug/deps/m.rlib", 7);
    d.file(&format!("{STRAY}/CACHEDIR.TAG"), 1);
    d.file(&format!("{STRAY}/debug/deps/o.rlib"), 62 * GIB / 10);
    d.file(
        "/vol/gate/stray-fingerprint/release/.fingerprint/x-1/lib-x",
        3,
    );
    d.file("/vol/build/hylla-test-apps/app/thing", 9);
    d.file("/vol/build/heavy-queue/runs/1/output.log", 1);
    d.file("/vol/build/heavy-bin/heavy", 1);
    d.file("/vol/build/lane-bin/lane", 1);
    d.file("/vol/build/serve.sh", 1);
    d.dir("/vol/build/heavy-queue-2.lock/x");
    d.file("/vol/build/hylla-stable-x/debug/deps/s.rlib", 1);
    d.file("/vol/build/sccache/0/a", 1);
    d.dir("/vol/build/.Spotlight-V100");
    d.file("/vol/build/hylla-hook-times.jsonl", 1);
    for lane in ["self", "busy", "open", "nolsof"] {
        d.file(
            &format!("/vol/build/hylla-build-wt-{lane}/.hylla-build-owner"),
            1,
        );
        d.file(
            &format!("/vol/build/hylla-build-wt-{lane}/debug/.cargo-lock"),
            0,
        );
        d.file(
            &format!("/vol/build/hylla-build-wt-{lane}/debug/deps/x.rlib"),
            1,
        );
    }
    d.file("/elsewhere/precious", 5);
    d.link("/vol/build/out-link", "/elsewhere");
    d.link("/vol/build/in-link", LANE);
    let open = FakeOpen(HashMap::from([
        (
            PathBuf::from("/vol/build/hylla-build-wt-open"),
            Open::Some("pids 4242".into()),
        ),
        (
            PathBuf::from("/vol/build/hylla-build-wt-nolsof"),
            Open::Unknown("could not run /usr/sbin/lsof: No such file or directory".into()),
        ),
    ]));
    let place = Place {
        roots: vec![PathBuf::from("/vol/build"), PathBuf::from("/vol/gate")],
        log: PathBuf::from("/vol/build/build-empty.log"),
        own_build: Some(PathBuf::from("/vol/build/hylla-build-wt-self")),
    };
    (d, open, place)
}

/// The flags of a run that deletes, or not, without `--skip-busy`.
fn del(delete: bool) -> Flags {
    Flags {
        delete,
        skip_busy: false,
    }
}

fn one(d: &FakeDisk, open: &FakeOpen, place: &Place, arg: &str, delete: bool) -> Report {
    run_with(d, open, place, &[PathBuf::from(arg)], del(delete), 0)
}

#[test]
fn each_allowed_shape_is_judged_and_sized_in_a_dry_run() {
    let cases = [
        (
            "a lane's build folder",
            LANE,
            "would empty /vol/build/hylla-build-wt-a: 0.0 GiB (",
        ),
        (
            "its debug folder",
            "/vol/build/hylla-build-wt-a/debug",
            "would empty /vol/build/hylla-build-wt-a/debug: ",
        ),
        (
            "its release folder",
            "/vol/build/hylla-build-wt-a/release",
            "would empty /vol/build/hylla-build-wt-a/release: ",
        ),
        (
            "a target triple",
            "/vol/build/hylla-build-wt-a/aarch64-apple-darwin",
            "would empty /vol/build/hylla-build-wt-a/aarch64-apple-darwin: ",
        ),
        (
            "its doc folder",
            "/vol/build/hylla-build-wt-a/doc",
            "would empty /vol/build/hylla-build-wt-a/doc: ",
        ),
        (
            "its tmp folder",
            "/vol/build/hylla-build-wt-a/tmp",
            "would empty /vol/build/hylla-build-wt-a/tmp: ",
        ),
        (
            "its package folder",
            "/vol/build/hylla-build-wt-a/package",
            "would empty /vol/build/hylla-build-wt-a/package: ",
        ),
        (
            "its nextest folder",
            "/vol/build/hylla-build-wt-a/nextest",
            "would empty /vol/build/hylla-build-wt-a/nextest: ",
        ),
        (
            "a trailing slash",
            "/vol/build/hylla-build-wt-a/debug/",
            "would empty /vol/build/hylla-build-wt-a/debug: ",
        ),
        (
            "a sibling of a marked lane",
            "/vol/build/hylla-build-wt-a-tauri",
            "would empty /vol/build/hylla-build-wt-a-tauri: ",
        ),
        (
            "the main checkout's folder",
            "/vol/build/hylla-build-main",
            "would empty /vol/build/hylla-build-main: ",
        ),
        (
            "a stray with a tag",
            STRAY,
            "would remove /vol/gate/other-build: 6.2 GiB (the whole folder)",
        ),
        (
            "a stray with a fingerprint",
            "/vol/gate/stray-fingerprint",
            "would remove /vol/gate/stray-fingerprint: ",
        ),
        (
            "'..' that stays inside",
            "/vol/build/hylla-build-main/../hylla-build-wt-a/debug",
            "would empty /vol/build/hylla-build-wt-a/debug: ",
        ),
    ];
    for (case, arg, want) in cases {
        let (d, open, place) = volume();
        let r = one(&d, &open, &place, arg, false);
        assert!(r.lines[0].starts_with(want), "{case}: {:?}", r.lines);
        assert_eq!(r.exit_code(), 0, "{case}");
        assert!(d.removed.borrow().is_empty(), "{case}");
    }
}

#[test]
fn each_refusal_names_its_reason_and_removes_nothing() {
    let cases = [
        ("a root itself", "/vol/build", "a build volume's root"),
        ("the other root", "/vol/gate/", "a build volume's root"),
        (
            "deeper than a top folder",
            "/vol/build/hylla-build-wt-a/debug/deps",
            "deeper than a build folder's top level",
        ),
        (
            "a symlink that leads out",
            "/vol/build/out-link",
            "a symlink",
        ),
        (
            "a path through a symlink out",
            "/vol/build/out-link/",
            "a symlink",
        ),
        (
            "a symlink that stays inside",
            "/vol/build/in-link",
            "a symlink",
        ),
        (
            "'..' that leads out",
            "/vol/build/hylla-build-wt-a/../../../elsewhere",
            "outside",
        ),
        ("outside both roots", "/elsewhere", "outside"),
        (
            "heavy-queue",
            "/vol/build/heavy-queue",
            "the run service's or the tools' own",
        ),
        (
            "heavy-bin",
            "/vol/build/heavy-bin",
            "the run service's or the tools' own",
        ),
        (
            "lane-bin",
            "/vol/build/lane-bin",
            "the run service's or the tools' own",
        ),
        (
            "serve.sh",
            "/vol/build/serve.sh",
            "the run service's or the tools' own",
        ),
        (
            "a folder inside heavy-queue",
            "/vol/build/heavy-queue/runs",
            "the run service's or the tools' own",
        ),
        (
            "hylla-stable-x",
            "/vol/build/hylla-stable-x",
            "the stable build's folder",
        ),
        (
            "hylla-stable-x/debug",
            "/vol/build/hylla-stable-x/debug",
            "the stable build's folder",
        ),
        (
            "sccache",
            "/vol/build/sccache",
            "sccache's shared compile cache",
        ),
        (
            "a folder named like a lock",
            "/vol/build/heavy-queue-2.lock",
            "named like a lock",
        ),
        (
            "a hidden system folder",
            "/vol/build/.Spotlight-V100",
            "hidden or system entry",
        ),
        (
            "a file under a root",
            "/vol/build/hylla-hook-times.jsonl",
            "a file directly under a volume root",
        ),
        (
            "a file in a build folder",
            "/vol/build/hylla-build-wt-a/.rustc_info.json",
            "a file, not a folder",
        ),
        (
            "a top folder cargo does not make",
            "/vol/build/hylla-build-wt-a/flycheck0",
            "no folder cargo makes",
        ),
        (
            "not build output",
            "/vol/build/hylla-test-apps",
            "does not look like build output",
        ),
        (
            "a missing path",
            "/vol/build/hylla-build-wt-gone",
            "does not exist",
        ),
        (
            "this command's own build folder",
            "/vol/build/hylla-build-wt-self",
            "the build folder this command runs from",
        ),
        (
            "open files",
            "/vol/build/hylla-build-wt-open",
            "files are open in it (pids 4242)",
        ),
        (
            "lsof missing",
            "/vol/build/hylla-build-wt-nolsof",
            "the open-file check could not run",
        ),
        (
            "a cargo build holds it",
            "/vol/build/hylla-build-wt-busy",
            "a cargo build holds it",
        ),
        (
            "a cargo build holds its profile",
            "/vol/build/hylla-build-wt-busy/debug",
            "a cargo build holds it",
        ),
    ];
    for (case, arg, why) in cases {
        for delete in [false, true] {
            let (d, open, place) = volume();
            let r = one(&d, &open, &place, arg, delete);
            assert!(
                r.lines[0].starts_with(&format!("refused {arg}: ")),
                "{case}: {:?}",
                r.lines
            );
            assert!(r.lines[0].contains(why), "{case}: {:?}", r.lines);
            assert_eq!(r.exit_code(), EXIT_REFUSED, "{case}");
            assert!(d.removed.borrow().is_empty(), "{case}");
            assert!(d.has("/elsewhere/precious"), "{case}");
        }
    }
}

#[test]
fn an_emptied_lane_keeps_its_marker_tag_and_cargo_locks() {
    let (d, open, place) = volume();
    let r = one(&d, &open, &place, LANE, true);
    assert_eq!(r.lines[0], "emptied /vol/build/hylla-build-wt-a: 0.0 GiB");
    assert_eq!(r.exit_code(), 0);
    let left: Vec<String> = d
        .nodes
        .borrow()
        .iter()
        .filter(|(k, n)| k.starts_with(LANE) && matches!(n, Node::File(_)))
        .map(|(k, _)| k.strip_prefix(LANE).unwrap().display().to_string())
        .collect();
    assert_eq!(
        left,
        [
            ".hylla-build-owner",
            "CACHEDIR.TAG",
            "aarch64-apple-darwin/debug/.cargo-lock",
            "debug/.cargo-lock",
            "release/.cargo-lock",
        ]
    );
    assert!(d.has("/vol/build/hylla-build-wt-a-tauri/debug/deps/s.rlib"));
}

#[test]
fn an_emptied_profile_folder_keeps_its_locks_and_touches_nothing_beside_it() {
    let (d, open, place) = volume();
    let r = one(&d, &open, &place, "/vol/build/hylla-build-wt-a/debug", true);
    assert_eq!(r.exit_code(), 0, "{:?}", r.lines);
    assert!(d.has(&format!("{LANE}/debug/.cargo-lock")));
    assert!(!d.has(&format!("{LANE}/debug/deps")));
    assert!(!d.has(&format!("{LANE}/debug/.fingerprint")));
    assert!(d.has(&format!("{LANE}/release/deps/r.rlib")));
    assert!(d.has(&format!("{LANE}/.rustc_info.json")));
}

#[test]
fn a_claimed_folder_is_emptied_and_a_stray_removed_whole() {
    let cases = [
        (
            "a sibling",
            "/vol/build/hylla-build-wt-a-tauri",
            "emptied",
            true,
        ),
        (
            "the main checkout's",
            "/vol/build/hylla-build-main",
            "emptied",
            true,
        ),
        ("a stray with a tag", STRAY, "removed", false),
        (
            "a stray with a fingerprint",
            "/vol/gate/stray-fingerprint",
            "removed",
            false,
        ),
    ];
    for (case, arg, verb, stays) in cases {
        let (d, open, place) = volume();
        let r = one(&d, &open, &place, arg, true);
        assert!(
            r.lines[0].starts_with(&format!("{verb} {arg}: ")),
            "{case}: {:?}",
            r.lines
        );
        assert_eq!(d.has(arg), stays, "{case}");
        assert!(!d.has(&format!("{arg}/debug/deps")), "{case}");
    }
    let (d, open, place) = volume();
    let r = one(&d, &open, &place, STRAY, true);
    assert_eq!(r.lines[0], "removed /vol/gate/other-build: 6.2 GiB");
    assert_eq!(*d.removed.borrow(), [PathBuf::from(STRAY)]);
}

#[test]
fn a_dry_run_removes_and_logs_nothing() {
    let (d, open, place) = volume();
    let args: Vec<PathBuf> = [
        LANE,
        STRAY,
        "/vol/build/hylla-build-main",
        "/vol/build/heavy-queue",
    ]
    .iter()
    .map(PathBuf::from)
    .collect();
    let before = d.nodes.borrow().len();
    let r = run_with(&d, &open, &place, &args, del(false), 0);
    assert!(d.removed.borrow().is_empty());
    assert_eq!(d.nodes.borrow().len(), before);
    assert!(d.log.borrow().is_empty());
    assert_eq!(
        r.lines.last().unwrap(),
        "dry run, nothing removed; --delete would free 6.2 GiB in all"
    );
    assert_eq!(r.exit_code(), EXIT_REFUSED);
}

#[test]
fn a_refused_folder_never_stops_the_others() {
    let (d, open, place) = volume();
    let args = [
        PathBuf::from("/vol/build/heavy-queue"),
        PathBuf::from(STRAY),
    ];
    let r = run_with(&d, &open, &place, &args, del(true), 0);
    assert!(r.lines[0].starts_with("refused /vol/build/heavy-queue: "));
    assert!(r.lines[1].starts_with("removed /vol/gate/other-build: "));
    assert_eq!(r.lines[2], "freed 6.2 GiB in all");
    assert!(!d.has(STRAY));
    assert!(d.has("/vol/build/heavy-queue/runs/1/output.log"));
}

/// A case name, the arguments, `--delete`, the path whose removal fails, whether the log fails,
/// and the exit code.
type ExitCase<'a> = (&'a str, &'a [&'a str], bool, Option<&'a str>, bool, i32);

#[test]
fn the_exit_code_says_refused_failed_or_clean() {
    let cases: [ExitCase<'_>; 6] = [
        ("clean", &[STRAY, LANE], true, None, false, 0),
        ("clean dry run", &[STRAY], false, None, false, 0),
        (
            "one refused",
            &[STRAY, "/vol/build/lane-bin"],
            true,
            None,
            false,
            EXIT_REFUSED,
        ),
        (
            "a removal fails",
            &[STRAY],
            true,
            Some(STRAY),
            false,
            EXIT_IO,
        ),
        (
            "refused and failed",
            &["/vol/build/lane-bin", STRAY],
            true,
            Some(STRAY),
            false,
            EXIT_IO,
        ),
        (
            "the log cannot be written",
            &[STRAY],
            true,
            None,
            true,
            EXIT_IO,
        ),
    ];
    for (case, args, delete, fail, log_fails, want) in cases {
        let (mut d, open, place) = volume();
        d.fail_remove = fail.iter().map(PathBuf::from).collect();
        d.log_fails = log_fails;
        let args: Vec<PathBuf> = args.iter().map(PathBuf::from).collect();
        let r = run_with(&d, &open, &place, &args, del(delete), 0);
        assert_eq!(r.exit_code(), want, "{case}: {:?}", r.lines);
    }
}

#[test]
fn skip_busy_skips_only_a_busy_folder() {
    // A case name, the argument, the line's start and what it holds, and whether it is a refusal.
    let cases = [
        (
            "a cargo build holds it",
            "/vol/build/hylla-build-wt-busy",
            "skipped",
            "a cargo build holds it",
        ),
        (
            "a cargo build holds its profile",
            "/vol/build/hylla-build-wt-busy/debug",
            "skipped",
            "a cargo build holds it",
        ),
        (
            "open files",
            "/vol/build/hylla-build-wt-open",
            "skipped",
            "files are open in it (pids 4242)",
        ),
        (
            "lsof missing still refuses",
            "/vol/build/hylla-build-wt-nolsof",
            "refused",
            "the open-file check could not run",
        ),
        (
            "outside both roots still refuses",
            "/elsewhere",
            "refused",
            "outside",
        ),
        (
            "sccache still refuses",
            "/vol/build/sccache",
            "refused",
            "sccache's shared compile cache",
        ),
        (
            "this command's own build folder still refuses",
            "/vol/build/hylla-build-wt-self",
            "refused",
            "the build folder this command runs from",
        ),
        (
            "a missing path still refuses",
            "/vol/build/hylla-build-wt-gone",
            "refused",
            "does not exist",
        ),
    ];
    for (case, arg, verdict, why) in cases {
        for delete in [false, true] {
            let (d, open, place) = volume();
            let flags = Flags {
                delete,
                skip_busy: true,
            };
            let r = run_with(&d, &open, &place, &[PathBuf::from(arg)], flags, 0);
            assert!(
                r.lines[0].starts_with(&format!("{verdict} {arg}: ")),
                "{case}: {:?}",
                r.lines
            );
            assert!(r.lines[0].contains(why), "{case}: {:?}", r.lines);
            let (want_exit, want_skipped) = if verdict == "skipped" {
                (0, 1)
            } else {
                (EXIT_REFUSED, 0)
            };
            assert_eq!(r.exit_code(), want_exit, "{case}: {:?}", r.lines);
            assert_eq!(r.skipped, want_skipped, "{case}");
            assert!(
                r.lines
                    .last()
                    .unwrap()
                    .ends_with(&format!("; {want_skipped} skipped as busy")),
                "{case}: {:?}",
                r.lines
            );
            assert!(d.removed.borrow().is_empty(), "{case}");
            assert!(d.has("/elsewhere/precious"), "{case}");
        }
    }
}

#[test]
fn skip_busy_mixed_runs_end_by_what_was_refused() {
    // A case name, the arguments, the exit code, and the last line.
    let cases: [(&str, &[&str], i32, &str); 3] = [
        (
            "one emptied, one skipped",
            &[STRAY, "/vol/build/hylla-build-wt-busy"],
            0,
            "freed 6.2 GiB in all; 1 skipped as busy",
        ),
        (
            "one skipped, one refused",
            &["/vol/build/hylla-build-wt-open", "/vol/build/lane-bin"],
            EXIT_REFUSED,
            "freed 0.0 GiB in all; 1 skipped as busy",
        ),
        (
            "two skipped",
            &[
                "/vol/build/hylla-build-wt-open",
                "/vol/build/hylla-build-wt-busy",
            ],
            0,
            "freed 0.0 GiB in all; 2 skipped as busy",
        ),
    ];
    for (case, args, want, last) in cases {
        let (d, open, place) = volume();
        let args: Vec<PathBuf> = args.iter().map(PathBuf::from).collect();
        let flags = Flags {
            delete: true,
            skip_busy: true,
        };
        let r = run_with(&d, &open, &place, &args, flags, 0);
        assert_eq!(r.exit_code(), want, "{case}: {:?}", r.lines);
        assert_eq!(r.lines.last().unwrap(), last, "{case}");
        assert!(
            d.has("/vol/build/hylla-build-wt-busy/debug/deps/x.rlib"),
            "{case}"
        );
        assert!(
            d.has("/vol/build/hylla-build-wt-open/debug/deps/x.rlib"),
            "{case}"
        );
    }
    let (d, open, place) = volume();
    let args = [
        PathBuf::from(STRAY),
        PathBuf::from("/vol/build/hylla-build-wt-busy"),
    ];
    let flags = Flags {
        delete: true,
        skip_busy: true,
    };
    let r = run_with(&d, &open, &place, &args, flags, 0);
    assert_eq!(r.lines[0], "removed /vol/gate/other-build: 6.2 GiB");
    assert!(
        r.lines[1].starts_with("skipped /vol/build/hylla-build-wt-busy: a cargo build holds it"),
        "{:?}",
        r.lines
    );
    assert!(!d.has(STRAY));
    assert!(
        d.log
            .borrow()
            .contains("\t/vol/build/hylla-build-wt-busy\t0\tskipped: ")
    );
}

#[test]
fn without_skip_busy_the_last_line_names_no_skips() {
    for delete in [false, true] {
        let (d, open, place) = volume();
        let r = one(&d, &open, &place, "/vol/build/hylla-build-wt-busy", delete);
        assert!(
            !r.lines.last().unwrap().contains("skipped"),
            "{:?}",
            r.lines
        );
        assert_eq!(r.skipped, 0);
    }
}

#[test]
fn a_delete_run_logs_one_line_per_folder() {
    let (d, open, place) = volume();
    let args = [PathBuf::from(STRAY), PathBuf::from("/vol/build/sccache")];
    run_with(&d, &open, &place, &args, del(true), 86_400);
    let log = d.log.borrow();
    let lines: Vec<&str> = log.lines().collect();
    assert_eq!(lines.len(), 2, "{log}");
    assert_eq!(
        lines[0],
        format!(
            "1970-01-02 00:00 UTC\t{STRAY}\t{}\tremoved",
            62 * GIB / 10 + 1
        )
    );
    assert!(lines[1].starts_with("1970-01-02 00:00 UTC\t/vol/build/sccache\t0\trefused: "));
}

#[test]
fn the_log_loses_its_oldest_half_past_its_limit() {
    let cases = [
        ("under the limit", "a\nb\n", 10, "a\nb\n"),
        ("at the limit", "aaaa\nbbbb\n", 10, "aaaa\nbbbb\n"),
        (
            "over: starts at a whole line",
            "aaaa\nbbbb\ncccc\n",
            10,
            "cccc\n",
        ),
        ("over with no line end after half", "aaaaaaaaaaaa", 10, ""),
    ];
    for (case, text, limit, want) in cases {
        assert_eq!(cut_log(text, limit), want, "{case}");
    }
}

#[test]
fn target_triples_and_cargo_top_folders_are_known_by_name() {
    for name in [
        "debug",
        "release",
        "doc",
        "package",
        "tmp",
        "nextest",
        "aarch64-apple-darwin",
        "aarch64-apple-ios-sim",
        "x86_64-unknown-linux-gnu",
        "wasm32-unknown-unknown",
    ] {
        assert!(is_top_folder(name), "{name}");
    }
    for name in [
        "flycheck0",
        "debugging",
        "incremental",
        "deps",
        "a-b",
        "-apple-darwin",
        "Aarch64-apple-darwin",
        "x--y",
    ] {
        assert!(!is_top_folder(name), "{name}");
    }
}

#[test]
fn lsof_output_is_read_from_stdout_and_fails_closed() {
    use std::os::unix::process::ExitStatusExt as _;
    use std::process::ExitStatus;
    let exit = |code: i32| ExitStatus::from_raw(code << 8);
    let cases = [
        (
            "a pid",
            exit(1),
            &b"18645\n"[..],
            &b""[..],
            Some(Open::Some("pids 18645".into())),
        ),
        ("nothing, exit 1", exit(1), b"", b"", Some(Open::Clear)),
        ("nothing, exit 0", exit(0), b"", b"", Some(Open::Clear)),
        ("usage on stderr", exit(1), b"", b"lsof: usage", None),
        ("exit 2", exit(2), b"", b"", None),
        ("killed", ExitStatus::from_raw(9), b"", b"", None),
    ];
    for (case, status, out, err, want) in cases {
        let got = read_lsof(status, out, err);
        match want {
            Some(w) => assert_eq!(got, w, "{case}"),
            None => assert!(matches!(got, Open::Unknown(_)), "{case}: {got:?}"),
        }
    }
}

/// A real volume root in a temporary folder the test removes.
fn real_volume() -> (tempfile::TempDir, PathBuf, Place) {
    let tmp = tempfile::tempdir().unwrap();
    let base = fs::canonicalize(tmp.path()).unwrap();
    let vol = base.join("vol");
    fs::create_dir(&vol).unwrap();
    let place = Place {
        roots: vec![vol.clone()],
        log: vol.join(LOG_NAME),
        own_build: None,
    };
    (tmp, base, place)
}

fn put(path: &Path, text: &str) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, text).unwrap();
}

#[test]
fn really_empties_a_target_folder_and_keeps_the_marker() {
    let (_tmp, base, place) = real_volume();
    let lane = base.join("vol/hylla-build-wt-r");
    put(&lane.join(OWNER_MARKER), r#"{"worktree":"/l/wt-r"}"#);
    put(
        &lane.join(CACHEDIR_TAG),
        "Signature: 8a477f597d28d172789f06886806bc55",
    );
    put(&lane.join(".rustc_info.json"), "{}");
    put(&lane.join("debug/.cargo-lock"), "");
    put(
        &lane.join("debug/deps/libx-0123456789abcdef.rlib"),
        "object code",
    );
    put(
        &lane.join("debug/.fingerprint/x-0123456789abcdef/lib-x"),
        "hash",
    );
    put(&lane.join("tmp/scratch"), "t");
    let r = run_with(
        &RealDisk,
        &FakeOpen::default(),
        &place,
        std::slice::from_ref(&lane),
        del(true),
        0,
    );
    assert_eq!(r.exit_code(), 0, "{:?}", r.lines);
    assert!(
        r.lines[0].starts_with(&format!("emptied {}: ", lane.display())),
        "{:?}",
        r.lines
    );
    assert!(lane.join(OWNER_MARKER).is_file());
    assert!(lane.join(CACHEDIR_TAG).is_file());
    assert!(lane.join("debug/.cargo-lock").is_file());
    for gone in [
        ".rustc_info.json",
        "debug/deps",
        "debug/.fingerprint",
        "tmp",
    ] {
        assert!(!lane.join(gone).exists(), "{gone}");
    }
    let log = fs::read_to_string(&place.log).unwrap();
    assert!(
        log.contains(&format!("\t{}\t", lane.display())) && log.ends_with("\temptied\n"),
        "{log}"
    );
}

#[test]
fn really_refuses_a_symlink_that_leads_out_and_leaves_the_outside_intact() {
    let (_tmp, base, place) = real_volume();
    let outside = base.join("outside");
    put(&outside.join("CACHEDIR.TAG"), "tag");
    put(&outside.join("debug/deps/precious"), "keep me");
    std::os::unix::fs::symlink(&outside, base.join("vol/link")).unwrap();
    put(&base.join("vol/hylla-build-wt-r/.hylla-build-owner"), "{}");
    let args = [
        base.join("vol/link"),
        base.join("vol/link/debug"),
        base.join("vol/hylla-build-wt-r/../../outside"),
    ];
    let r = run_with(&RealDisk, &FakeOpen::default(), &place, &args, del(true), 0);
    assert_eq!(r.exit_code(), EXIT_REFUSED, "{:?}", r.lines);
    for (line, arg) in r.lines.iter().zip(&args) {
        assert!(
            line.starts_with(&format!("refused {}: ", arg.display())),
            "{line}"
        );
    }
    assert_eq!(
        fs::read_to_string(outside.join("debug/deps/precious")).unwrap(),
        "keep me"
    );
    assert!(base.join("vol/link").symlink_metadata().is_ok());
}

#[test]
fn really_refuses_a_folder_whose_cargo_lock_a_build_holds() {
    let (_tmp, base, place) = real_volume();
    let lane = base.join("vol/hylla-build-wt-r");
    put(&lane.join(OWNER_MARKER), "{}");
    put(&lane.join("debug/deps/x"), "x");
    put(&lane.join("debug/.cargo-lock"), "");
    let build = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(lane.join("debug/.cargo-lock"))
        .unwrap();
    build.lock().unwrap();
    let r = run_with(
        &RealDisk,
        &FakeOpen::default(),
        &place,
        std::slice::from_ref(&lane),
        del(true),
        0,
    );
    assert_eq!(r.exit_code(), EXIT_REFUSED, "{:?}", r.lines);
    assert!(
        r.lines[0].contains("a cargo build holds it"),
        "{:?}",
        r.lines
    );
    assert!(lane.join("debug/deps/x").is_file());
    let flags = Flags {
        delete: true,
        skip_busy: true,
    };
    let r = run_with(
        &RealDisk,
        &FakeOpen::default(),
        &place,
        std::slice::from_ref(&lane),
        flags,
        0,
    );
    assert_eq!(r.exit_code(), 0, "{:?}", r.lines);
    assert!(
        r.lines[0].starts_with(&format!(
            "skipped {}: a cargo build holds it",
            lane.display()
        )),
        "{:?}",
        r.lines
    );
    assert!(lane.join("debug/deps/x").is_file());
    drop(build);
}
