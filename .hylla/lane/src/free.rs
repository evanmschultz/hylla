//! Frees the build output of a lane that landed: the lane's build folders on the two build
//! volumes, and nothing else. One policy decides what goes; a folder cargo or any process uses
//! is left, and nothing here ever fails the command that asked.

use std::ffi::OsString;
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};
use std::process::{Child, Output, Stdio};
use std::time::{Duration, Instant};

use camino::Utf8Path;

use crate::Done;
use crate::cmd::cut::{build_folder, build_folder_name};
use crate::git::{Git, failure};
use crate::lanes::{canonical, parse_porcelain};
use crate::machine::{
    BUILD_PREFIX, BUILD_SIBLINGS, BUILD_VOLUME_VAR, BUILD_VOLUMES, CARGO, CARGO_LOCKS, MAIN_BUILD,
    STABLE_PREFIX, TEST_POLL_VAR,
};

/// What freeing does to one build folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    /// In each profile folder, keeps the newest build of each artifact and removes the older
    /// ones: xtask's `build-trim --delete` with one unit kept per group.
    KeepNewest,
    /// Removes the whole contents of each profile folder but cargo's lock files. The build
    /// folder's own files (`CACHEDIR.TAG`, the owner marker, `.rustc_info.json`) stay.
    Empty,
}

impl Policy {
    fn word(self) -> &'static str {
        match self {
            Self::KeepNewest => "kept the newest build of each artifact",
            Self::Empty => "emptied its profile folders",
        }
    }

    fn verb(self) -> &'static str {
        match self {
            Self::KeepNewest => "trimming",
            Self::Empty => "emptying",
        }
    }
}

/// The policy `lane land` and `lane free` use. The developer picks one of the two; a switch is
/// this one line.
pub const POLICY: Policy = Policy::KeepNewest;

/// The variable that sets how many units of one group xtask's build-trim keeps, and the value
/// keep-newest gives it.
const KEEP_VAR: &str = "XTASK_OBJECT_KEEP_PER_CRATE";
const KEEP_NEWEST_UNITS: &str = "1";

/// The file cargo writes at the top of every build folder it builds in; a folder that holds it
/// is another build folder, never a profile folder.
const BUILD_FOLDER_MARK: &str = ".rustc_info.json";

/// How long one folder's trim may run before freeing stops waiting, ends the trim and leaves
/// the folder, so a landing never hangs on it.
pub const TRIM_LIMIT: Duration = Duration::from_secs(5 * 60);

/// How often the wait for a trim looks whether it ended.
const TRIM_STEP: Duration = Duration::from_millis(500);

/// What one policy run reports.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Freed {
    /// The GiB the run says it removed, when it says so.
    pub gib: Option<f64>,
    /// How many units it removed only in part.
    pub in_part: usize,
}

/// Reads xtask build-trim's printed lines: the GiB each removal line names, summed, and how
/// many units it removed only in part.
pub fn read_trim(stdout: &str) -> Freed {
    let mut freed = Freed::default();
    for line in stdout.lines() {
        if line.starts_with("warning:") {
            if line.ends_with(" removed only in part") {
                freed.in_part += 1;
            }
            continue;
        }
        let Some(at) = line.find(": removed ").or_else(|| line.find(": pruned ")) else {
            continue;
        };
        let rest = &line[at..];
        let Some(end) = rest.find(" GiB") else {
            continue;
        };
        if let Some(n) = rest[..end]
            .rsplit(' ')
            .next()
            .and_then(|n| n.parse::<f64>().ok())
        {
            freed.gib = Some(freed.gib.unwrap_or(0.0) + n);
        }
    }
    freed
}

/// The slow edges of freeing one folder: the file system, cargo's lock, lsof, xtask and the
/// terminal.
pub trait Edge {
    /// Prints `line` at once, before a slow step starts.
    fn announce(&self, line: &str);
    /// The real path of `path` when it is an existing folder; `None` when it is not there.
    fn canonical(&self, path: &Path) -> Option<PathBuf>;
    /// Whether a cargo build holds a lock in one of the folder's profile folders.
    fn cargo_holds(&self, folder: &Path) -> Result<bool, String>;
    /// Whether any process has a file open under the folder.
    fn files_open(&self, folder: &Path) -> Result<bool, String>;
    /// The bytes the folder takes on disk.
    fn disk_bytes(&self, folder: &Path) -> u64;
    /// Runs the keep-newest policy on the folder.
    fn keep_newest(&self, folder: &Path) -> Result<Freed, String>;
    /// Runs the empty policy on the folder.
    fn empty(&self, folder: &Path) -> Result<Freed, String>;
}

/// The one place that decides what freeing removes from `folder`.
pub fn apply(edge: &dyn Edge, policy: Policy, folder: &Path) -> Result<Freed, String> {
    match policy {
        Policy::KeepNewest => edge.keep_newest(folder),
        Policy::Empty => edge.empty(folder),
    }
}

/// One printed line about one folder; `left` when the folder was left for a reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Line {
    pub text: String,
    pub left: bool,
}

impl Line {
    fn left(folder: &Path, why: &str) -> Self {
        Self {
            text: format!("build output: {} left: {why}", folder.display()),
            left: true,
        }
    }
}

/// Why `folder` may not be freed as a build folder of the lane whose folder is named
/// `lane_dir`, or `None` when it may. `folder` and `roots` are real paths. `others` names the
/// build folder of every other worktree, the main checkout's included.
pub fn refuse(
    folder: &Path,
    lane_dir: &str,
    roots: &[PathBuf],
    others: &[String],
) -> Option<String> {
    let Some(name) = folder.file_name().and_then(|n| n.to_str()) else {
        return Some("it has no folder name".to_owned());
    };
    if !folder
        .parent()
        .is_some_and(|p| roots.iter().any(|r| r == p))
    {
        return Some("it is not directly inside a build volume".to_owned());
    }
    if name == MAIN_BUILD {
        return Some("it is the main checkout's build folder".to_owned());
    }
    if name.starts_with(STABLE_PREFIX) {
        return Some("it is a stable build's folder".to_owned());
    }
    let own = format!("{BUILD_PREFIX}{}", lane_dir.to_ascii_lowercase());
    let named =
        |base: &str| name == base || BUILD_SIBLINGS.iter().any(|s| name == format!("{base}{s}"));
    if lane_dir.is_empty() || !named(&own) {
        return Some("it is not named for this lane".to_owned());
    }
    if others.iter().any(|o| named(o)) {
        return Some("another worktree's build folders have the same name".to_owned());
    }
    None
}

/// The folders a lane's build folders are looked for in: the folder `var` names in place of
/// both volumes, or each volume that exists. A value that is not an absolute path to an existing
/// folder frees nothing.
pub fn roots_from(var: Option<OsString>) -> Result<Vec<PathBuf>, String> {
    let real = |p: &Path| fs::canonicalize(p).unwrap_or_else(|_| p.to_path_buf());
    match var {
        Some(value) => {
            let path = PathBuf::from(value);
            if path.is_absolute() && path.is_dir() {
                Ok(vec![real(&path)])
            } else {
                Err(format!(
                    "{BUILD_VOLUME_VAR} names no absolute path to an existing folder"
                ))
            }
        }
        None => Ok(BUILD_VOLUMES
            .iter()
            .map(Path::new)
            .filter(|p| p.is_dir())
            .map(real)
            .collect()),
    }
}

/// What one lane's freeing reads before it acts.
#[derive(Debug, Clone)]
pub struct Scope {
    /// The lane's folder name.
    pub lane_dir: String,
    /// The folder the lane's build file names, when it names one.
    pub named: Option<PathBuf>,
    pub roots: Vec<PathBuf>,
    pub others: Vec<String>,
}

/// The build folder name of every worktree in `git worktree list --porcelain -z`'s output but
/// `lane`, then the main checkout's.
pub fn others_from(listed: &str, lane: &Utf8Path) -> Vec<String> {
    let mut others: Vec<String> = parse_porcelain(listed)
        .into_iter()
        .map(|(path, _)| canonical(&path))
        .filter(|path| path.as_path() != lane)
        .filter_map(|path| build_folder_name(&path))
        .collect();
    others.push(MAIN_BUILD.to_owned());
    others
}

impl Scope {
    /// Reads the scope of the lane at `lane` through `git`, which runs in any worktree.
    pub fn read(git: &Git, lane: &Utf8Path) -> Result<Self, String> {
        let lane_dir = lane
            .file_name()
            .ok_or_else(|| format!("{lane} has no folder name"))?
            .to_owned();
        let roots = roots_from(std::env::var_os(BUILD_VOLUME_VAR))?;
        let listed = git
            .run(&["worktree", "list", "--porcelain", "-z"])
            .map_err(|e| format!("the worktrees could not be listed: {e}"))?;
        let others = others_from(&listed, lane);
        let named = build_folder(lane)
            .map_err(|e| e.to_string())?
            .map(|p| p.into_std_path_buf());
        Ok(Self {
            lane_dir,
            named,
            roots,
            others,
        })
    }
}

/// Frees each build folder of the lane in `scope` by `policy`: one line per folder found.
pub fn free_lane(edge: &dyn Edge, policy: Policy, scope: &Scope) -> Vec<Line> {
    let own = format!("{BUILD_PREFIX}{}", scope.lane_dir.to_ascii_lowercase());
    let mut candidates: Vec<PathBuf> = Vec::new();
    for root in &scope.roots {
        candidates.push(root.join(&own));
        for sibling in BUILD_SIBLINGS {
            candidates.push(root.join(format!("{own}{sibling}")));
        }
    }
    if let Some(named) = &scope.named
        && !candidates.contains(named)
    {
        candidates.push(named.clone());
    }
    let mut lines = Vec::new();
    let mut passed = Vec::new();
    for candidate in candidates {
        let Some(real) = edge.canonical(&candidate) else {
            continue;
        };
        if real != candidate {
            lines.push(Line::left(
                &candidate,
                &format!("it leads to {}, never freed", real.display()),
            ));
            continue;
        }
        if let Some(why) = refuse(&real, &scope.lane_dir, &scope.roots, &scope.others) {
            lines.push(Line::left(&real, &why));
            continue;
        }
        passed.push(real);
    }
    if !passed.is_empty() {
        edge.announce(&format!(
            "freeing build output of {}: {} {} folder(s)…",
            scope.lane_dir,
            policy.verb(),
            passed.len()
        ));
    }
    for folder in passed {
        lines.push(free_folder(edge, policy, &folder));
    }
    if lines.is_empty() {
        lines.push(Line {
            text: format!(
                "build output: no build folder of {} to free",
                scope.lane_dir
            ),
            left: false,
        });
    }
    lines
}

/// Frees one folder that passed the path rule, unless cargo or any process uses it.
fn free_folder(edge: &dyn Edge, policy: Policy, folder: &Path) -> Line {
    match edge.cargo_holds(folder) {
        Ok(false) => {}
        Ok(true) => return Line::left(folder, "a cargo build holds its lock"),
        Err(e) => return Line::left(folder, &format!("its cargo lock could not be tested: {e}")),
    }
    match edge.files_open(folder) {
        Ok(false) => {}
        Ok(true) => return Line::left(folder, "a process has a file open in it"),
        Err(e) => return Line::left(folder, &format!("lsof could not tell: {e}")),
    }
    let freed = match apply(edge, policy, folder) {
        Ok(freed) => freed,
        Err(e) => return Line::left(folder, &e),
    };
    // The size comes from the policy's own report when it gives one; else one walk after.
    let size = match freed.gib {
        Some(gib) => format!("freed {gib:.1} GiB"),
        None => format!("{} MiB left", edge.disk_bytes(folder) / (1024 * 1024)),
    };
    if freed.in_part > 0 {
        return Line {
            text: format!(
                "build output: {} left in part: {} unit(s) removed only in part; {size}",
                folder.display(),
                freed.in_part
            ),
            left: true,
        };
    }
    let text = match freed.gib {
        Some(_) => format!(
            "build output: {} {size} ({})",
            folder.display(),
            policy.word()
        ),
        None => format!(
            "build output: {} {}; {size}",
            folder.display(),
            policy.word()
        ),
    };
    Line { text, left: false }
}

/// `lane land`'s last step: frees the landed lane's build output, or says in one line why it
/// is `kept`. It prints every line and hands `done` back as it was: the merge is done, so
/// nothing here changes the landing's exit code.
pub fn after_land(
    edge: &dyn Edge,
    scope: Result<Scope, String>,
    kept: Option<&str>,
    done: Done,
) -> Done {
    let lines = match (kept, scope) {
        (Some(why), _) => vec![format!("build output: left, {why}")],
        (None, Err(e)) => vec![format!("build output: nothing freed: {e}")],
        (None, Ok(scope)) => free_lane(edge, POLICY, &scope)
            .into_iter()
            .map(|l| l.text)
            .collect(),
    };
    for line in lines {
        println!("{line}");
    }
    done
}

/// The real edges, with xtask run from the main checkout `main`.
pub struct RealEdge<'a> {
    pub main: &'a Utf8Path,
}

impl Edge for RealEdge<'_> {
    fn announce(&self, line: &str) {
        use std::io::Write as _;
        println!("{line}");
        let _ = std::io::stdout().flush();
    }

    fn canonical(&self, path: &Path) -> Option<PathBuf> {
        let real = fs::canonicalize(path).ok()?;
        real.is_dir().then_some(real)
    }

    fn cargo_holds(&self, folder: &Path) -> Result<bool, String> {
        for profile in profile_dirs(folder) {
            match hold_locks(&profile, false) {
                Ok(_) => {}
                Err(Held::Busy) => return Ok(true),
                Err(Held::Failed(e)) => return Err(e),
            }
        }
        Ok(false)
    }

    fn files_open(&self, folder: &Path) -> Result<bool, String> {
        let folder = Utf8Path::from_path(folder)
            .ok_or_else(|| format!("{} is not UTF-8", folder.display()))?;
        crate::cmd::has_open_files(folder).map_err(|e| e.to_string())
    }

    fn disk_bytes(&self, folder: &Path) -> u64 {
        disk_bytes(folder)
    }

    fn keep_newest(&self, folder: &Path) -> Result<Freed, String> {
        let folder = folder
            .to_str()
            .ok_or_else(|| format!("{} is not UTF-8", folder.display()))?;
        let args = [
            "run",
            "--locked",
            "--quiet",
            "--package",
            "xtask",
            "--",
            "build-trim",
            folder,
            "--delete",
        ];
        let mut child = crate::cmd::land::proof_command(self.main, &args)
            .env(KEEP_VAR, KEEP_NEWEST_UNITS)
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("could not start {CARGO}: {e}"))?;
        // Each pipe is read on its own thread, so a full pipe never stalls the trim.
        let read = |pipe: Option<Box<dyn std::io::Read + Send>>| {
            std::thread::spawn(move || {
                let mut buf = Vec::new();
                if let Some(mut p) = pipe {
                    let _ = p.read_to_end(&mut buf);
                }
                buf
            })
        };
        let out_reader = read(child.stdout.take().map(|p| Box::new(p) as _));
        let err_reader = read(child.stderr.take().map(|p| Box::new(p) as _));
        let step = test_step().unwrap_or(TRIM_STEP);
        let start = Instant::now();
        let ended = wait_bounded(
            &mut child,
            TRIM_LIMIT,
            &mut || std::thread::sleep(step),
            &mut || start.elapsed(),
        )?;
        if !ended {
            // A reader may wait on a pipe a grandchild still holds, so neither is joined here.
            return Err(format!(
                "the trim did not finish in {} minutes",
                TRIM_LIMIT.as_secs() / 60
            ));
        }
        let status = child
            .wait()
            .map_err(|e| format!("could not wait for {CARGO}: {e}"))?;
        let out = Output {
            status,
            stdout: out_reader.join().unwrap_or_default(),
            stderr: err_reader.join().unwrap_or_default(),
        };
        if !out.status.success() {
            return Err(failure(CARGO, self.main, &args, &out).to_string());
        }
        let stdout = String::from_utf8_lossy(&out.stdout);
        match stdout
            .lines()
            .find(|l| l.starts_with("build trim: skipped"))
        {
            Some(line) => Err(line.trim_start_matches("build trim: ").to_owned()),
            None => Ok(read_trim(&stdout)),
        }
    }

    fn empty(&self, folder: &Path) -> Result<Freed, String> {
        empty_profiles(folder).map(|()| Freed::default())
    }
}

/// The time between two looks at a trim under [`TEST_POLL_VAR`], when it names whole
/// milliseconds, so a test's trim is seen to end at once. The limit counts real time either way.
fn test_step() -> Option<Duration> {
    std::env::var(TEST_POLL_VAR)
        .ok()?
        .trim()
        .parse()
        .ok()
        .map(Duration::from_millis)
}

/// A process freeing waits on: whether it ended, and a way to end it.
pub trait Running {
    /// True once it has ended.
    fn ended(&mut self) -> Result<bool, String>;
    /// Ends it and reaps it.
    fn stop(&mut self) -> Result<(), String>;
}

impl Running for Child {
    fn ended(&mut self) -> Result<bool, String> {
        self.try_wait()
            .map(|s| s.is_some())
            .map_err(|e| format!("could not wait for {CARGO}: {e}"))
    }

    fn stop(&mut self) -> Result<(), String> {
        self.kill()
            .map_err(|e| format!("could not end {CARGO}: {e}"))?;
        self.wait()
            .map(drop)
            .map_err(|e| format!("could not wait for {CARGO}: {e}"))
    }
}

/// Waits for `child` for at most `limit` by `waited`, the time spent since the wait began, looking
/// once after each `sleep`, and ends it when the limit is spent. True when it ended by itself.
pub fn wait_bounded(
    child: &mut dyn Running,
    limit: Duration,
    sleep: &mut dyn FnMut(),
    waited: &mut dyn FnMut() -> Duration,
) -> Result<bool, String> {
    loop {
        if child.ended()? {
            return Ok(true);
        }
        if waited() >= limit {
            child.stop()?;
            return Ok(false);
        }
        sleep();
    }
}

/// The profile folders of the build folder `target`, as xtask's `build_trim::profile_dirs`
/// finds them: each folder directly in it that holds `incremental`, `deps` or `.fingerprint`
/// (`debug`, `release`), and each folder one deeper that holds `deps` and `.fingerprint` (a
/// target triple's profile). A folder holding cargo's mark is another build folder and is never
/// one. Sorted.
pub fn profile_dirs(target: &Path) -> Vec<PathBuf> {
    let real_dirs = |dir: &Path| -> Vec<PathBuf> {
        let Ok(it) = fs::read_dir(dir) else {
            return Vec::new();
        };
        it.flatten()
            .map(|e| e.path())
            .filter(|p| is_real_dir(p) && !p.join(BUILD_FOLDER_MARK).exists())
            .collect()
    };
    let has = |dir: &Path, sub: &str| is_real_dir(&dir.join(sub));
    let mut out = Vec::new();
    for top in real_dirs(target) {
        if ["incremental", "deps", ".fingerprint"]
            .iter()
            .any(|s| has(&top, s))
        {
            out.push(top);
            continue;
        }
        out.extend(
            real_dirs(&top)
                .into_iter()
                .filter(|p| has(p, "deps") && has(p, ".fingerprint")),
        );
    }
    out.sort();
    out
}

fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_dir())
}

/// Why cargo's locks in a profile folder could not be held.
#[derive(Debug, PartialEq, Eq)]
enum Held {
    /// Another process holds one: a cargo build runs there.
    Busy,
    Failed(String),
}

/// Holds every cargo lock file in `profile`, exclusively and without waiting, for as long as the
/// returned files live. With `create`, a missing lock file is made and held, as xtask's
/// build-trim does before it removes anything, so a build that starts meanwhile waits on it;
/// without, only the ones that exist are held. One that is a symlink is never opened.
fn hold_locks(profile: &Path, create: bool) -> Result<Vec<fs::File>, Held> {
    let mut held = Vec::new();
    for name in CARGO_LOCKS {
        let path = profile.join(name);
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound && !create => continue,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Held::Failed(format!("{}: {e}", path.display()))),
            Ok(m) if m.file_type().is_symlink() => {
                return Err(Held::Failed(format!(
                    "{} is a symlink, never cargo's lock file",
                    path.display()
                )));
            }
            Ok(_) => {}
        }
        let file = fs::OpenOptions::new()
            .read(true)
            .write(create)
            .create(create)
            .truncate(false)
            .open(&path)
            .map_err(|e| Held::Failed(format!("open {}: {e}", path.display())))?;
        match file.try_lock() {
            Ok(()) => held.push(file),
            Err(fs::TryLockError::WouldBlock) => return Err(Held::Busy),
            Err(fs::TryLockError::Error(e)) => {
                return Err(Held::Failed(format!("lock {}: {e}", path.display())));
            }
        }
    }
    Ok(held)
}

/// The empty policy: under cargo's locks, made where missing, removes every entry of each
/// profile folder but the lock files themselves, so a build that waits on a lock never finds a
/// second one. Only a folder that holds cargo's `.rustc_info.json` is emptied.
pub fn empty_profiles(folder: &Path) -> Result<(), String> {
    let mark = folder.join(BUILD_FOLDER_MARK);
    if !fs::symlink_metadata(&mark).is_ok_and(|m| m.file_type().is_file()) {
        return Err(format!(
            "it holds no {BUILD_FOLDER_MARK}, so it is no cargo build folder"
        ));
    }
    let profiles = profile_dirs(folder);
    let mut held = Vec::new();
    for profile in &profiles {
        match hold_locks(profile, true) {
            Ok(files) => held.extend(files),
            Err(Held::Busy) => return Err("a cargo build holds its lock".to_owned()),
            Err(Held::Failed(e)) => return Err(e),
        }
    }
    for profile in &profiles {
        let entries =
            fs::read_dir(profile).map_err(|e| format!("read {}: {e}", profile.display()))?;
        for entry in entries.flatten() {
            let path = entry.path();
            if entry
                .file_name()
                .to_str()
                .is_some_and(|n| CARGO_LOCKS.contains(&n))
            {
                continue;
            }
            let removed = if is_real_dir(&path) {
                fs::remove_dir_all(&path)
            } else {
                fs::remove_file(&path)
            };
            removed.map_err(|e| format!("remove {}: {e}", path.display()))?;
        }
    }
    drop(held);
    Ok(())
}

/// The bytes the tree at `path` takes on disk, by allocated blocks. Symlinks are counted as
/// themselves and never followed; what cannot be read counts as nothing.
pub fn disk_bytes(path: &Path) -> u64 {
    use std::os::unix::fs::MetadataExt as _;
    let Ok(meta) = fs::symlink_metadata(path) else {
        return 0;
    };
    let own = meta.blocks().saturating_mul(512);
    if !meta.file_type().is_dir() {
        return own;
    }
    let Ok(entries) = fs::read_dir(path) else {
        return own;
    };
    entries
        .flatten()
        .fold(own, |sum, e| sum.saturating_add(disk_bytes(&e.path())))
}

#[cfg(test)]
mod tests {
    use std::cell::{Cell, RefCell};

    use camino::Utf8PathBuf;

    use super::*;

    const MIB: u64 = 1024 * 1024;

    /// A hand-written fake of the edges: the folders that exist, the links among them, and
    /// what cargo, lsof and the policies answer. It records every policy it ran.
    #[derive(Default)]
    struct Fake {
        present: Vec<PathBuf>,
        links: Vec<(PathBuf, PathBuf)>,
        held: Option<Result<bool, String>>,
        open: Option<Result<bool, String>>,
        fails: bool,
        /// What the policy run reports.
        report: Freed,
        acted: Cell<bool>,
        /// How many times the size was walked.
        walks: Cell<usize>,
        said: RefCell<Vec<String>>,
        ran: RefCell<Vec<(&'static str, PathBuf)>>,
    }

    impl Fake {
        fn act(&self, what: &'static str, folder: &Path) -> Result<Freed, String> {
            self.ran.borrow_mut().push((what, folder.to_path_buf()));
            if self.fails {
                return Err("xtask failed".to_owned());
            }
            self.acted.set(true);
            Ok(self.report.clone())
        }
    }

    impl Edge for Fake {
        fn announce(&self, line: &str) {
            self.said.borrow_mut().push(line.to_owned());
        }
        fn canonical(&self, path: &Path) -> Option<PathBuf> {
            if let Some((_, to)) = self.links.iter().find(|(from, _)| from == path) {
                return Some(to.clone());
            }
            self.present.iter().find(|p| *p == path).cloned()
        }
        fn cargo_holds(&self, _: &Path) -> Result<bool, String> {
            self.held.clone().unwrap_or(Ok(false))
        }
        fn files_open(&self, _: &Path) -> Result<bool, String> {
            self.open.clone().unwrap_or(Ok(false))
        }
        fn disk_bytes(&self, _: &Path) -> u64 {
            self.walks.set(self.walks.get() + 1);
            if self.acted.get() { MIB } else { 3 * MIB }
        }
        fn keep_newest(&self, folder: &Path) -> Result<Freed, String> {
            self.act("keep-newest", folder)
        }
        fn empty(&self, folder: &Path) -> Result<Freed, String> {
            self.act("empty", folder)
        }
    }

    fn roots() -> Vec<PathBuf> {
        vec![
            PathBuf::from("/Volumes/HyllaBuild"),
            PathBuf::from("/Volumes/HyllaGate"),
        ]
    }

    fn scope() -> Scope {
        Scope {
            lane_dir: "wt-x".to_owned(),
            named: Some(PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-x")),
            roots: roots(),
            others: vec!["hylla-build-wt-y".to_owned(), MAIN_BUILD.to_owned()],
        }
    }

    #[test]
    fn only_a_build_folder_of_this_lane_directly_in_a_volume_may_be_freed() {
        let others = vec![
            "hylla-build-wt-y".to_owned(),
            "hylla-build-wt-x-tauri".to_owned(),
            MAIN_BUILD.to_owned(),
        ];
        let outside = Some("not directly inside");
        let not_ours = Some("not named for this lane");
        let shared = Some("another worktree");
        let main = Some("main checkout");
        let stable = Some("stable");
        // `B/` is the build volume and `G/` the gate volume.
        let cases: [(&str, &str, &str, Option<&str>); 13] = [
            ("own", "wt-x", "B/hylla-build-wt-x", None),
            ("gate volume", "wt-x", "G/hylla-build-wt-x", None),
            ("mobile", "wt-x", "B/hylla-build-wt-x-mobile", None),
            ("upper case", "wt-X", "B/hylla-build-wt-x", None),
            ("shared", "wt-x", "B/hylla-build-wt-x-tauri", shared),
            ("main", "main", "B/hylla-build-main", main),
            ("stable", "wt-x", "B/hylla-stable-dda8-x", stable),
            ("other lane", "wt-x", "B/hylla-build-wt-y", not_ours),
            ("longer", "wt-x", "B/hylla-build-wt-x-other", not_ours),
            ("outside", "wt-x", "/tmp/hylla-build-wt-x", outside),
            ("deeper", "wt-x", "B/sub/hylla-build-wt-x", outside),
            ("a volume", "wt-x", "/Volumes/HyllaBuild", outside),
            ("root", "wt-x", "/", Some("no folder name")),
        ];
        for (case, lane, folder, want) in cases {
            let folder = folder
                .replace("B/", "/Volumes/HyllaBuild/")
                .replace("G/", "/Volumes/HyllaGate/");
            let got = refuse(Path::new(&folder), lane, &roots(), &others);
            match want {
                None => assert_eq!(got, None, "{case}"),
                Some(words) => assert!(
                    got.as_deref().is_some_and(|g| g.contains(words)),
                    "{case}: {got:?}"
                ),
            }
        }
    }

    #[test]
    fn the_volumes_are_the_real_ones_unless_a_folder_is_named_and_a_bad_name_frees_nothing() {
        let real = roots_from(None).expect("the real volumes");
        assert!(
            real.iter().all(|r| BUILD_VOLUMES
                .iter()
                .any(|v| fs::canonicalize(v).ok().as_ref() == Some(r))),
            "{real:?}"
        );
        let tmp = tempfile::tempdir().expect("tmp");
        let canon = fs::canonicalize(tmp.path()).expect("canon");
        assert_eq!(roots_from(Some(tmp.path().into())), Ok(vec![canon]));
        let missing = tmp.path().join("missing");
        for bad in [missing.into_os_string(), "relative".into(), "".into()] {
            assert!(roots_from(Some(bad.clone())).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn each_found_folder_of_the_lane_is_freed_and_nothing_else_is_touched() {
        let own = PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-x");
        let tauri = PathBuf::from("/Volumes/HyllaGate/hylla-build-wt-x-tauri");
        let link = PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-x-mobile");
        let elsewhere = PathBuf::from("/elsewhere/hylla-build-wt-x");
        let other = PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-y");
        let fake = Fake {
            present: vec![own.clone(), tauri.clone(), other.clone(), elsewhere.clone()],
            links: vec![(link, other)],
            ..Fake::default()
        };
        let mut s = scope();
        s.named = Some(elsewhere);
        let lines = free_lane(&fake, Policy::Empty, &s);
        let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
        assert_eq!(lines.len(), 4, "{texts:#?}");
        assert!(
            texts
                .iter()
                .any(|t| t.contains("hylla-build-wt-x-mobile left: it leads to")),
            "{texts:#?}"
        );
        assert!(
            texts
                .iter()
                .any(|t| t.contains("/elsewhere/hylla-build-wt-x left: it is not directly inside")),
            "{texts:#?}"
        );
        assert_eq!(
            fake.ran
                .borrow()
                .iter()
                .map(|(_, p)| p.clone())
                .collect::<Vec<_>>(),
            vec![own, tauri]
        );
    }

    #[test]
    fn a_lane_with_no_build_folder_says_so_in_one_line() {
        let lines = free_lane(&Fake::default(), POLICY, &scope());
        assert_eq!(
            lines,
            vec![Line {
                text: "build output: no build folder of wt-x to free".to_owned(),
                left: false,
            }]
        );
    }

    #[test]
    fn a_folder_cargo_or_any_process_uses_is_left_and_named_why() {
        let own = PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-x");
        type Answer = Option<Result<bool, String>>;
        let cases: [(&str, Answer, Answer, &str); 4] = [
            (
                "cargo holds its lock",
                Some(Ok(true)),
                None,
                "a cargo build holds its lock",
            ),
            (
                "the lock test fails",
                Some(Err("eperm".into())),
                None,
                "its cargo lock could not be tested: eperm",
            ),
            (
                "a file is open",
                None,
                Some(Ok(true)),
                "a process has a file open in it",
            ),
            (
                "lsof fails",
                None,
                Some(Err("exit 2".into())),
                "lsof could not tell: exit 2",
            ),
        ];
        for (case, held, open, why) in cases {
            for policy in [Policy::KeepNewest, Policy::Empty] {
                let fake = Fake {
                    present: vec![own.clone()],
                    held: held.clone(),
                    open: open.clone(),
                    ..Fake::default()
                };
                let lines = free_lane(&fake, policy, &scope());
                assert_eq!(
                    lines,
                    vec![Line {
                        text: format!("build output: {} left: {why}", own.display()),
                        left: true,
                    }],
                    "{case} {policy:?}"
                );
                assert!(fake.ran.borrow().is_empty(), "{case} {policy:?}");
            }
        }
    }

    #[test]
    fn the_policy_picks_what_runs_and_the_line_names_what_was_freed() {
        let own = PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-x");
        let policies = [
            (
                Policy::KeepNewest,
                "keep-newest",
                "trimming",
                "kept the newest build of each artifact",
            ),
            (
                Policy::Empty,
                "empty",
                "emptying",
                "emptied its profile folders",
            ),
        ];
        // (case, what the run reports, the line after the folder, left, size walks)
        let reports = [
            (
                "no size reported",
                Freed::default(),
                "{word}; 1 MiB left",
                false,
                1,
            ),
            (
                "a size reported",
                Freed {
                    gib: Some(0.4),
                    in_part: 0,
                },
                "freed 0.4 GiB ({word})",
                false,
                0,
            ),
            (
                "removed in part",
                Freed {
                    gib: Some(0.4),
                    in_part: 2,
                },
                "left in part: 2 unit(s) removed only in part; freed 0.4 GiB",
                true,
                0,
            ),
        ];
        for (policy, ran, verb, word) in policies {
            for (case, report, tail, left, walks) in &reports {
                let fake = Fake {
                    present: vec![own.clone()],
                    report: report.clone(),
                    ..Fake::default()
                };
                let lines = free_lane(&fake, policy, &scope());
                assert_eq!(
                    lines,
                    vec![Line {
                        text: format!(
                            "build output: {} {}",
                            own.display(),
                            tail.replace("{word}", word)
                        ),
                        left: *left,
                    }],
                    "{case} {policy:?}"
                );
                assert_eq!(*fake.ran.borrow(), vec![(ran, own.clone())], "{case}");
                assert_eq!(
                    fake.walks.get(),
                    *walks,
                    "{case} {policy:?}: one size walk at most"
                );
                assert_eq!(
                    *fake.said.borrow(),
                    vec![format!("freeing build output of wt-x: {verb} 1 folder(s)…")],
                    "{case} {policy:?}"
                );
            }
        }
    }

    #[test]
    fn nothing_is_announced_when_no_folder_passes_the_path_rule() {
        let fake = Fake {
            present: vec![PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-y")],
            ..Fake::default()
        };
        free_lane(&fake, POLICY, &scope());
        assert!(fake.said.borrow().is_empty());
    }

    #[test]
    fn build_trims_lines_give_the_size_it_removed_and_the_units_it_removed_in_part() {
        // (case, build-trim's stdout, the GiB read, units removed in part)
        let cases: [(&str, &str, Option<f64>, usize); 5] = [
            ("nothing printed", "", None, 0),
            (
                "two profile folders",
                "build trim: /b\nbuild output: debug: 9 units in 3 groups, 1.0 GiB; keeps the newest 1 of each group and the units those were built on\nbuild output: debug: removed 4 older units, 0.5 GiB\nbuild output: release: removed 1 older units, 0.2 GiB\n",
                Some(0.7),
                0,
            ),
            (
                "incremental state too",
                "incremental state: pruned 2 folders unused for over 48 hours, 1.5 GiB\nincremental state: 9.0 GiB over the 8.0 GiB limit: removed 1 least recently used variants, 1.0 GiB; 8.0 GiB left\n",
                Some(2.5),
                0,
            ),
            (
                "removed in part",
                "build output: debug: removed 2 older units, 0.1 GiB\nwarning: build output: unit 0123456789abcdef removed only in part\nwarning: build output: unit fedcba9876543210 removed only in part\n",
                Some(0.1),
                2,
            ),
            (
                "a dry run's line is no removal",
                "build output: debug: would remove 4 older units, 0.5 GiB\n",
                None,
                0,
            ),
        ];
        for (case, stdout, gib, in_part) in cases {
            let got = read_trim(stdout);
            assert_eq!(got.in_part, in_part, "{case}");
            match (got.gib, gib) {
                (Some(g), Some(w)) => assert!((g - w).abs() < 1e-9, "{case}: {g}"),
                (g, w) => assert_eq!(g, w, "{case}"),
            }
        }
    }

    /// A hand-written fake of a running trim: it ends after `ends_after` looks, or never.
    struct FakeRun {
        ends_after: Option<usize>,
        looks: usize,
        stopped: bool,
    }

    impl Running for FakeRun {
        fn ended(&mut self) -> Result<bool, String> {
            self.looks += 1;
            Ok(self.ends_after.is_some_and(|n| self.looks > n))
        }
        fn stop(&mut self) -> Result<(), String> {
            self.stopped = true;
            Ok(())
        }
    }

    #[test]
    fn a_trim_that_outlasts_the_limit_is_ended_and_one_that_ends_is_waited_for() {
        let limit = Duration::from_secs(5);
        let step = Duration::from_secs(1);
        // A clock that moves one step per sleep, so no test sleeps on real time.
        // (case, looks before it ends, ended by itself, sleeps, stopped)
        let cases = [
            ("ended at once", Some(0), true, 0, false),
            ("ends within the limit", Some(3), true, 3, false),
            ("ends on the last look", Some(5), true, 5, false),
            ("never ends", None, false, 5, true),
        ];
        for (case, ends_after, ended, sleeps, stopped) in cases {
            let mut run = FakeRun {
                ends_after,
                looks: 0,
                stopped: false,
            };
            let slept = Cell::new(0u32);
            let got = wait_bounded(
                &mut run,
                limit,
                &mut || slept.set(slept.get() + 1),
                &mut || step * slept.get(),
            );
            assert_eq!(got, Ok(ended), "{case}");
            assert_eq!(slept.get(), sleeps, "{case}");
            assert_eq!(run.stopped, stopped, "{case}");
        }
    }

    #[test]
    fn the_scope_names_every_other_worktrees_build_folder_and_mains() {
        let tmp = tempfile::tempdir().expect("tmp");
        let root =
            Utf8PathBuf::from_path_buf(fs::canonicalize(tmp.path()).expect("canon")).expect("utf8");
        for dir in ["main", "wt-x", "wt-Y", "wt-z"] {
            fs::create_dir_all(root.join(dir)).expect("dir");
        }
        let listed: String = ["main", "wt-x", "wt-Y", "wt-z", "gone"]
            .iter()
            .map(|d| format!("worktree {root}/{d}\0HEAD 0\0branch refs/heads/{d}\0\0"))
            .collect();
        assert_eq!(
            others_from(&listed, &root.join("wt-x")),
            vec![
                "hylla-build-main".to_owned(),
                "hylla-build-wt-y".to_owned(),
                "hylla-build-wt-z".to_owned(),
                MAIN_BUILD.to_owned(),
            ]
        );
    }

    #[test]
    fn a_failed_freeing_leaves_the_landing_done_as_it_was() {
        let own = PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-x");
        for done in [Done::All, Done::Partial] {
            let fake = Fake {
                present: vec![own.clone()],
                fails: true,
                ..Fake::default()
            };
            assert_eq!(after_land(&fake, Ok(scope()), None, done), done);
            assert_eq!(fake.ran.borrow().len(), 1);
            let held = Fake {
                present: vec![own.clone()],
                held: Some(Ok(true)),
                ..Fake::default()
            };
            assert_eq!(after_land(&held, Ok(scope()), None, done), done);
            assert_eq!(
                after_land(&Fake::default(), Err("no list".into()), None, done),
                done
            );
            let kept = Fake {
                present: vec![own.clone()],
                ..Fake::default()
            };
            assert_eq!(
                after_land(&kept, Ok(scope()), Some("as --keep-build asks"), done),
                done
            );
            assert!(kept.ran.borrow().is_empty());
        }
    }

    fn touch(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent");
        }
        fs::write(path, b"x").expect("write");
    }

    #[test]
    fn emptying_clears_each_profile_folder_and_keeps_the_folders_own_files_and_cargos_locks() {
        let tmp = tempfile::tempdir().expect("tmp");
        let t = tmp.path();
        let kept = [
            "CACHEDIR.TAG",
            ".hylla-build-owner",
            ".rustc_info.json",
            "debug/.cargo-lock",
            "aarch64-apple-ios/debug/.cargo-lock",
            "doc/index.html",
        ];
        let gone = [
            "debug/deps/libx-0123456789abcdef.rlib",
            "debug/.fingerprint/x-0123456789abcdef/lib-x",
            "debug/build/x-0123456789abcdef/out/o",
            "debug/lane",
            "release/incremental/x/s",
            "aarch64-apple-ios/debug/deps/liby.rlib",
            "aarch64-apple-ios/debug/.fingerprint/y/lib-y",
        ];
        for p in kept.iter().chain(&gone) {
            touch(&t.join(p));
        }
        empty_profiles(t).expect("emptied");
        for p in kept {
            assert!(t.join(p).exists(), "{p} kept");
        }
        for p in gone {
            assert!(!t.join(p).exists(), "{p} gone");
        }
        assert!(t.join("debug").is_dir() && t.join("release").is_dir());
    }

    #[test]
    fn a_held_cargo_lock_reads_as_busy_and_stops_the_emptying() {
        let tmp = tempfile::tempdir().expect("tmp");
        let t = tmp.path();
        touch(&t.join(BUILD_FOLDER_MARK));
        touch(&t.join("debug/.cargo-lock"));
        touch(&t.join("debug/deps/libx.rlib"));
        let edge = RealEdge {
            main: Utf8Path::new("/nowhere"),
        };
        assert_eq!(edge.cargo_holds(t), Ok(false));
        let lock = fs::File::open(t.join("debug/.cargo-lock")).expect("open");
        lock.try_lock().expect("the test holds the lock");
        assert_eq!(edge.cargo_holds(t), Ok(true));
        assert_eq!(
            empty_profiles(t),
            Err("a cargo build holds its lock".to_owned())
        );
        assert!(t.join("debug/deps/libx.rlib").exists());
        drop(lock);
        assert_eq!(edge.cargo_holds(t), Ok(false));
    }

    #[test]
    fn emptying_makes_and_holds_cargos_missing_lock_files_and_a_check_makes_none() {
        let tmp = tempfile::tempdir().expect("tmp");
        let t = tmp.path();
        touch(&t.join(BUILD_FOLDER_MARK));
        touch(&t.join("debug/deps/libx.rlib"));
        let edge = RealEdge {
            main: Utf8Path::new("/nowhere"),
        };
        assert_eq!(edge.cargo_holds(t), Ok(false));
        for name in CARGO_LOCKS {
            assert!(
                !t.join("debug").join(name).exists(),
                "{name}: a check makes none"
            );
        }
        let held = hold_locks(&t.join("debug"), true).expect("held");
        assert_eq!(held.len(), CARGO_LOCKS.len());
        for name in CARGO_LOCKS {
            assert!(t.join("debug").join(name).is_file(), "{name} made");
        }
        assert_eq!(edge.cargo_holds(t), Ok(true), "the made locks are held");
        drop(held);
        empty_profiles(t).expect("emptied");
        assert!(!t.join("debug/deps").exists());
        for name in CARGO_LOCKS {
            assert!(t.join("debug").join(name).is_file(), "{name} kept");
        }
    }

    #[test]
    fn emptying_refuses_a_folder_without_cargos_mark() {
        let tmp = tempfile::tempdir().expect("tmp");
        let t = tmp.path();
        touch(&t.join("debug/deps/libx.rlib"));
        let cases = [("missing", false), ("a folder, not a file", true)];
        for (case, as_folder) in cases {
            if as_folder {
                fs::create_dir_all(t.join(BUILD_FOLDER_MARK)).expect("mark folder");
            }
            assert_eq!(
                empty_profiles(t),
                Err(format!(
                    "it holds no {BUILD_FOLDER_MARK}, so it is no cargo build folder"
                )),
                "{case}"
            );
            assert!(t.join("debug/deps/libx.rlib").exists(), "{case}");
            assert!(!t.join("debug/.cargo-lock").exists(), "{case}");
        }
    }

    #[test]
    fn the_disk_size_counts_files_below_and_follows_no_link() {
        let tmp = tempfile::tempdir().expect("tmp");
        let t = tmp.path();
        fs::create_dir_all(t.join("a/b")).expect("dirs");
        fs::write(t.join("a/b/big"), vec![1u8; 64 * 1024]).expect("big");
        let before = disk_bytes(t);
        assert!(before >= 64 * 1024, "{before}");
        std::os::unix::fs::symlink(t.join("a"), t.join("link")).expect("link");
        assert!(disk_bytes(t) < before + 64 * 1024);
    }
}
