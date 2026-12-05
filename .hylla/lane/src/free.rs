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
    STABLE_PREFIX, test_step,
};

/// What freeing does to one build folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    /// In each profile folder, keeps the newest build of each artifact and removes the older
    /// ones: xtask's `build-trim --delete` with one unit kept per group.
    KeepNewest,
    /// Empties each build folder through xtask's `build-empty --delete --skip-busy`, the one
    /// reviewed tool that empties a build folder: a lane's build folder keeps its owner marker,
    /// `CACHEDIR.TAG` and cargo's lock files; a busy folder is skipped.
    Empty,
}

/// What keep-newest did to a folder, in its line.
const KEEP_NEWEST_WORD: &str = "kept the newest build of each artifact";

impl Policy {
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

/// How long one xtask run of freeing (one folder's trim, or one emptying of all the lane's
/// folders) may run before freeing stops waiting, ends its cargo and leaves the folders, so a
/// landing never hangs on it.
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
    fn canonical(&self, path: &Path) -> Result<Option<PathBuf>, String>;
    /// The worktree named by the owner marker, or `None` for an unmarked folder.
    fn owner(&self, folder: &Path) -> Result<Option<PathBuf>, String>;
    /// Whether a cargo build holds a lock in one of the folder's profile folders.
    fn cargo_holds(&self, folder: &Path) -> Result<bool, String>;
    /// Whether any process has a file open under the folder.
    fn files_open(&self, folder: &Path) -> Result<bool, String>;
    /// The bytes the folder takes on disk.
    fn disk_bytes(&self, folder: &Path) -> u64;
    /// Whether the folder holds cargo's [`BUILD_FOLDER_MARK`] as a file: xtask's build-trim
    /// refuses a folder without it, as one that is no cargo build folder.
    fn built_in(&self, folder: &Path) -> bool;
    /// Whether the folder holds a profile folder, as [`profile_dirs`] finds them: build output
    /// that a build stopped before cargo wrote its mark can leave.
    fn holds_output(&self, folder: &Path) -> bool;
    /// Runs the keep-newest policy on the folder.
    fn keep_newest(&self, folder: &Path) -> Result<Freed, String>;
    /// Runs cargo with `args` in the main checkout: xtask's build-empty, as
    /// [`build_empty_args`] builds them. An error means it did not run or did not end.
    fn build_empty(&self, args: &[String]) -> Result<Ran, String>;
}

/// How one xtask run ended and what it printed.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Ran {
    /// Its exit code; `None` when a signal ended it.
    pub code: Option<i32>,
    pub stdout: String,
    pub stderr: String,
}

/// The argv for cargo in the main checkout that empties `folders` through xtask's
/// build-empty, skipping a busy one.
pub fn build_empty_args(folders: &[PathBuf]) -> Result<Vec<String>, String> {
    let mut args: Vec<String> = [
        "run",
        "--locked",
        "--quiet",
        "--package",
        "xtask",
        "--",
        "build-empty",
    ]
    .map(String::from)
    .into();
    for folder in folders {
        let folder = folder
            .to_str()
            .ok_or_else(|| format!("{} is not UTF-8", folder.display()))?;
        args.push(folder.to_owned());
    }
    args.extend(["--delete", "--skip-busy"].map(String::from));
    Ok(args)
}

/// What build-empty's verdict for one folder becomes in freeing's line.
fn empty_line(folder: &Path, verdict: &str, tail: &str) -> Line {
    let freed = |how: &str| {
        let text = match tail
            .strip_suffix(" GiB")
            .and_then(|n| n.parse::<f64>().ok())
        {
            Some(gib) => format!(
                "build output: {} freed {gib:.1} GiB ({how})",
                folder.display()
            ),
            None => format!("build output: {} {how}: {tail}", folder.display()),
        };
        Line { text, left: false }
    };
    match verdict {
        "emptied" => freed("emptied by xtask build-empty"),
        "removed" => freed("removed whole by xtask build-empty"),
        "skipped" => Line::left(
            folder,
            &format!("xtask build-empty skipped it as busy: {tail}"),
        ),
        "refused" => Line::left(folder, &format!("xtask build-empty refused it: {tail}")),
        _ => Line::left(folder, &format!("xtask build-empty failed on it: {tail}")),
    }
}

/// The verdicts build-empty starts a folder's line with.
const EMPTY_VERDICTS: [&str; 5] = ["emptied", "removed", "skipped", "refused", "failed"];

/// Reads build-empty's run over `folders`: one line per folder, by the verdict it printed for
/// that folder, or left when it printed none; then each other line it printed, but its total,
/// and on a failed exit the last line of its error output. A failed exit always leaves at
/// least one line marked `left`, even when every folder has a successful verdict.
pub fn read_empty(folders: &[PathBuf], ran: &Ran) -> Vec<Line> {
    let exit = ran
        .code
        .map_or_else(|| "a signal ended it".to_owned(), |c| format!("exit {c}"));
    let mut used = vec![false; ran.stdout.lines().count()];
    let mut lines = Vec::new();
    for folder in folders {
        let prefix = format!("{}: ", folder.display());
        let found = ran.stdout.lines().enumerate().find_map(|(i, line)| {
            let (verdict, rest) = line.split_once(' ')?;
            let tail = rest.strip_prefix(&prefix)?;
            EMPTY_VERDICTS
                .contains(&verdict)
                .then_some((i, verdict, tail))
        });
        lines.push(match found {
            Some((i, verdict, tail)) => {
                used[i] = true;
                empty_line(folder, verdict, tail)
            }
            None => Line::left(
                folder,
                &format!("xtask build-empty printed no line for it ({exit})"),
            ),
        });
    }
    let left = ran.code != Some(0);
    let total = |l: &str| l.starts_with("freed ") && l.contains(" GiB in all");
    for (i, line) in ran.stdout.lines().enumerate() {
        if used[i] || line.trim().is_empty() || total(line) {
            continue;
        }
        lines.push(Line {
            text: format!("build output: xtask build-empty: {line}"),
            left,
        });
    }
    if left {
        if let Some(last) = ran.stderr.lines().rev().find(|l| !l.trim().is_empty()) {
            lines.push(Line {
                text: format!("build output: xtask build-empty ({exit}): {}", last.trim()),
                left,
            });
        } else if !lines.iter().any(|line| line.left) {
            lines.push(Line {
                text: format!("build output: xtask build-empty failed ({exit})"),
                left,
            });
        }
    }
    lines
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
/// `lane_dir`, or `None` when its location and name are allowed.
pub fn refuse(folder: &Path, lane_dir: &str, roots: &[PathBuf]) -> Option<String> {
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
    if lane_dir.is_empty() || !named_for(name, &own) {
        return Some("it is not named for this lane".to_owned());
    }
    None
}

fn named_for(name: &str, base: &str) -> bool {
    name == base || BUILD_SIBLINGS.iter().any(|s| name == format!("{base}{s}"))
}

fn collision(folder: &Path, others: &[String]) -> Option<&'static str> {
    let name = folder.file_name()?.to_str()?;
    others
        .iter()
        .any(|o| named_for(name, o))
        .then_some("another worktree's build folders have the same name")
}

/// The allowed parents of a registered build folder: the folder `var` names in place of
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
    /// The canonical worktree path that must own the registered folder.
    pub lane: PathBuf,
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
        let roots = roots_from(std::env::var_os(BUILD_VOLUME_VAR))?;
        let listed = git
            .run(&["worktree", "list", "--porcelain", "-z"])
            .map_err(|e| format!("the worktrees could not be listed: {e}"))?;
        let others = others_from(&listed, lane);
        let named = build_folder(lane)
            .map_err(|e| e.to_string())?
            .map(|p| p.into_std_path_buf());
        Ok(Self {
            lane: lane.as_std_path().to_owned(),
            named,
            roots,
            others,
        })
    }
}

/// Frees each build folder of the lane in `scope` by `policy`: one line per folder found.
pub fn free_lane(edge: &dyn Edge, policy: Policy, scope: &Scope) -> Vec<Line> {
    let lane_dir = scope
        .lane
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    let own = format!("{BUILD_PREFIX}{}", lane_dir.to_ascii_lowercase());
    let Some(base) = &scope.named else {
        return vec![Line::left(&scope.lane, "no registered build folder")];
    };
    let validate = |folder: &Path, sibling: bool| validate_folder(edge, scope, folder, sibling);
    if base.file_name().and_then(|n| n.to_str()) != Some(&own) {
        return vec![Line::left(base, "not the base build folder of this lane")];
    }
    let mut lines = Vec::new();
    let mut passed = Vec::new();
    match validate(base, false) {
        Err(line) => return vec![line],
        Ok(false) => {}
        Ok(true) => {
            passed.push(base.clone());
            for suffix in BUILD_SIBLINGS {
                let sibling = base.with_file_name(format!("{own}{suffix}"));
                match validate(&sibling, true) {
                    Ok(true) => passed.push(sibling),
                    Ok(false) => {}
                    Err(line) => lines.push(line),
                }
            }
        }
    }
    if !passed.is_empty() {
        edge.announce(&format!(
            "freeing build output of {}: {} {} folder(s)…",
            lane_dir,
            policy.verb(),
            passed.len()
        ));
    }
    passed.retain(|folder| match validate(folder, folder != base) {
        Ok(true) => true,
        Ok(false) => false,
        Err(line) => {
            lines.push(line);
            false
        }
    });
    run_policy(edge, policy, lane_dir, passed, lines)
}

fn validate_folder(
    edge: &dyn Edge,
    scope: &Scope,
    folder: &Path,
    sibling: bool,
) -> Result<bool, Line> {
    let lane_dir = scope
        .lane
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("");
    if let Some(why) = refuse(folder, lane_dir, &scope.roots) {
        return Err(Line::left(folder, &why));
    }
    let Some(real) = edge.canonical(folder).map_err(|e| Line::left(folder, &e))? else {
        return Ok(false);
    };
    if let Some(why) = collision(folder, &scope.others) {
        return Err(Line::left(folder, why));
    }
    if real != folder {
        return Err(Line::left(
            folder,
            &format!("it leads to {}, never freed", real.display()),
        ));
    }
    match edge.owner(folder) {
        Ok(None) if sibling => Ok(true),
        Ok(Some(owner)) if !sibling && owner == scope.lane => Ok(true),
        Ok(Some(owner)) => Err(Line::left(
            folder,
            &format!("claimed by {}", owner.display()),
        )),
        Ok(None) => Err(Line::left(
            folder,
            "the registered folder has no owner marker",
        )),
        Err(e) => Err(Line::left(folder, &e)),
    }
}

fn run_policy(
    edge: &dyn Edge,
    policy: Policy,
    lane_dir: &str,
    passed: Vec<PathBuf>,
    mut lines: Vec<Line>,
) -> Vec<Line> {
    match policy {
        Policy::KeepNewest => {
            for folder in passed {
                lines.push(free_folder(edge, &folder));
            }
        }
        // build-empty makes its own busy checks, failing closed, and skips a busy folder.
        Policy::Empty if !passed.is_empty() => {
            match build_empty_args(&passed).and_then(|args| edge.build_empty(&args)) {
                Ok(ran) => lines.extend(read_empty(&passed, &ran)),
                Err(e) => lines.extend(passed.iter().map(|f| Line::left(f, &e))),
            }
        }
        Policy::Empty => {}
    }
    if lines.is_empty() {
        lines.push(Line {
            text: format!("build output: no build folder of {lane_dir} to free"),
            left: false,
        });
    }
    lines
}

/// Trims one folder that passed the path rule by keep-newest, unless cargo or any process uses it.
fn free_folder(edge: &dyn Edge, folder: &Path) -> Line {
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
    // build-trim refuses a folder with no mark as no cargo build folder. An emptied one (build-empty
    // removes the mark) holds nothing to trim; one with profile folders still holds output, which
    // only build-empty removes.
    if !edge.built_in(folder) {
        if edge.holds_output(folder) {
            return Line::left(
                folder,
                &format!(
                    "no {BUILD_FOLDER_MARK} but build output present, which build-trim refuses; nothing trimmed"
                ),
            );
        }
        return Line {
            text: format!(
                "build output: {} holds no cargo build (no {BUILD_FOLDER_MARK}), so there is nothing to trim; {} MiB",
                folder.display(),
                edge.disk_bytes(folder) / (1024 * 1024)
            ),
            left: false,
        };
    }
    let freed = match edge.keep_newest(folder) {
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
            "build output: {} {size} ({KEEP_NEWEST_WORD})",
            folder.display()
        ),
        None => format!(
            "build output: {} {KEEP_NEWEST_WORD}; {size}",
            folder.display()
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

/// Read-only scope check. Only the worker consumes a request and runs the policy.
#[cfg(target_os = "macos")]
pub fn verify_worker(
    main: &Path,
    lane: &Path,
    expected: &Path,
    operation: &str,
    targets: &[PathBuf],
) -> Result<PathBuf, String> {
    let utf8 = |p: &Path| {
        camino::Utf8PathBuf::from_path_buf(p.to_owned()).map_err(|_| "path is not UTF-8".to_owned())
    };
    let main = utf8(main)?;
    let lane = utf8(lane)?;
    let git = Git::at(&lane);
    let allowed = match POLICY {
        Policy::KeepNewest => operation == "build-trim" && targets.len() == 1,
        Policy::Empty => operation == "build-empty" && !targets.is_empty(),
    };
    if !allowed {
        return Err("operation does not match the installed cleanup policy".into());
    }
    if !git.is_clean(true).map_err(|e| e.to_string())? {
        return Err("the cleanup lane has uncommitted files".into());
    }
    let base = format!("{}/{}", crate::REMOTE, crate::DEFAULT_BRANCH);
    if !git.is_ancestor("HEAD", &base).map_err(|e| e.to_string())?
        && !crate::cmd::land::only_clean_merges(&git, "HEAD", &base).map_err(|e| e.to_string())?
    {
        return Err("the lane holds work that did not land".into());
    }
    let git = Git::at(&main);
    let listed = git
        .run(&["worktree", "list", "--porcelain", "-z"])
        .map_err(|e| e.to_string())?;
    if !parse_porcelain(&listed)
        .iter()
        .any(|(path, _)| canonical(path) == lane)
        || main == lane
        || crate::lanes::is_gate(&lane)
    {
        return Err("not a listed cleanup lane".into());
    }
    let edge = RealEdge {
        main: &main,
        worker: None,
    };
    verify_targets(&edge, expected, targets, &Scope::read(&git, &lane)?)?;
    Ok(Git::at(&lane)
        .git_dir()
        .map_err(|e| e.to_string())?
        .join(crate::lane_lock::LOCK_FILE)
        .into_std_path_buf())
}

#[cfg(any(test, target_os = "macos"))]
fn verify_targets(
    edge: &dyn Edge,
    expected: &Path,
    targets: &[PathBuf],
    scope: &Scope,
) -> Result<(), String> {
    let lane = Utf8Path::from_path(&scope.lane).ok_or("lane is not UTF-8")?;
    if scope.named.as_deref() != Some(expected)
        || build_folder_name(lane).as_deref() != expected.file_name().and_then(|s| s.to_str())
    {
        return Err("the registered base build folder changed".into());
    }
    for folder in std::iter::once(expected).chain(targets.iter().map(PathBuf::as_path)) {
        if folder.parent() != expected.parent()
            || !validate_folder(edge, scope, folder, folder != expected)
                .map_err(|line| line.text)?
        {
            return Err(format!(
                "{} is not a current cleanup target",
                folder.display()
            ));
        }
    }
    Ok(())
}

/// The real edges, with xtask run from the main checkout `main`.
pub struct RealEdge<'a> {
    pub main: &'a Utf8Path,
    pub worker: Option<(&'a crate::lane_lock::LaneHold, &'a Scope)>,
}

impl Edge for RealEdge<'_> {
    fn announce(&self, line: &str) {
        use std::io::Write as _;
        println!("{line}");
        let _ = std::io::stdout().flush();
    }

    fn canonical(&self, path: &Path) -> Result<Option<PathBuf>, String> {
        match fs::symlink_metadata(path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(e) => return Err(format!("could not inspect it: {e}")),
            Ok(_) => {}
        }
        let real = fs::canonicalize(path).map_err(|e| format!("could not resolve it: {e}"))?;
        let meta = fs::metadata(&real).map_err(|e| format!("could not inspect it: {e}"))?;
        if !meta.is_dir() {
            return Err("it is not a directory".into());
        }
        Ok(Some(real))
    }

    fn owner(&self, folder: &Path) -> Result<Option<PathBuf>, String> {
        #[derive(serde::Deserialize)]
        struct Owner {
            worktree: PathBuf,
        }
        let out = std::process::Command::new("hylla-build")
            .arg("--root")
            .arg(folder.parent().ok_or("no volume")?)
            .arg("inspect-owner")
            .arg(folder)
            .output()
            .map_err(|e| e.to_string())?;
        if !out.status.success() {
            return Err(format!(
                "hylla-build inspect-owner: {}",
                String::from_utf8_lossy(&out.stderr).trim()
            ));
        }
        serde_json::from_slice::<Option<Owner>>(&out.stdout)
            .map(|owner| owner.map(|o| o.worktree))
            .map_err(|e| e.to_string())
    }

    fn cargo_holds(&self, folder: &Path) -> Result<bool, String> {
        held_cargo_lock(folder).map(|held| held.is_some())
    }

    fn files_open(&self, folder: &Path) -> Result<bool, String> {
        let folder = Utf8Path::from_path(folder)
            .ok_or_else(|| format!("{} is not UTF-8", folder.display()))?;
        crate::cmd::has_open_files(folder).map_err(|e| e.to_string())
    }

    fn disk_bytes(&self, folder: &Path) -> u64 {
        disk_bytes(folder)
    }

    fn built_in(&self, folder: &Path) -> bool {
        fs::symlink_metadata(folder.join(BUILD_FOLDER_MARK)).is_ok_and(|m| m.file_type().is_file())
    }

    fn holds_output(&self, folder: &Path) -> bool {
        !profile_dirs(folder).is_empty()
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
        let out = self.run_bounded(&args, Some((KEEP_VAR, KEEP_NEWEST_UNITS)), "trim")?;
        let stdout = String::from_utf8_lossy(&out.stdout);
        match stdout
            .lines()
            .find(|l| l.starts_with("build trim: skipped"))
        {
            Some(line) => Err(line.trim_start_matches("build trim: ").to_owned()),
            None => Ok(read_trim(&stdout)),
        }
    }

    fn build_empty(&self, args: &[String]) -> Result<Ran, String> {
        let args: Vec<&str> = args.iter().map(String::as_str).collect();
        let out = self.run_bounded(&args, None, "emptying")?;
        Ok(Ran {
            code: out.status.code(),
            stdout: String::from_utf8_lossy(&out.stdout).into_owned(),
            stderr: String::from_utf8_lossy(&out.stderr).into_owned(),
        })
    }
}

impl RealEdge<'_> {
    /// Runs cargo with `args` in the main checkout, with the proof's environment and `env`, for
    /// at most [`TRIM_LIMIT`]; past it, ends the cargo and says the `what` did not finish.
    fn run_bounded(
        &self,
        args: &[&str],
        env: Option<(&str, &str)>,
        what: &str,
    ) -> Result<Output, String> {
        let (hold, scope) = self.worker.ok_or("no held lane for a cleanup worker")?;
        let lane = scope.lane.to_str().ok_or("lane is not UTF-8")?;
        let base = scope
            .named
            .as_deref()
            .and_then(Path::to_str)
            .ok_or("no registered target")?;
        let (cargo, task) = args.split_at(6);
        let scoped: Vec<_> = cargo
            .iter()
            .copied()
            .chain(["lane-cleanup", lane, base])
            .chain(task.iter().copied())
            .collect();
        let mut cmd = crate::cmd::land::proof_command(self.main, &scoped);
        if let Some((key, value)) = env {
            cmd.env(key, value);
        }
        let (result, received) = hold
            .handoff(self.main.as_str(), &scoped[7..], |id| {
                let (input, mut writer) = std::io::pipe().map_err(|e| e.to_string())?;
                std::io::Write::write_all(&mut writer, &id).map_err(|e| e.to_string())?;
                drop(writer);
                self.wait_for_worker(cmd, input, what)
            })
            .map_err(|e| e.to_string())?;
        let out = result?;
        // Keep the child error when it failed before consuming the request. With a receipt,
        // build-empty can report which folders it acted on before the failure.
        if !out.status.success() && (task.first() == Some(&"build-trim") || received.is_err()) {
            return Err(failure(CARGO, self.main, &scoped, &out).to_string());
        }
        received.map_err(|e| e.to_string())?;
        Ok(out)
    }

    fn wait_for_worker(
        &self,
        mut cmd: std::process::Command,
        input: std::io::PipeReader,
        what: &str,
    ) -> Result<Output, String> {
        let mut child = cmd
            .stdin(input)
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| format!("could not start {CARGO}: {e}"))?;
        // Each pipe is read on its own thread, so a full pipe never stalls the run.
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
        // Under the test key only the step shortens; the limit counts real time either way.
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
            return Err(unfinished(what));
        }
        let status = child
            .wait()
            .map_err(|e| format!("could not wait for {CARGO}: {e}"))?;
        Ok(Output {
            status,
            stdout: out_reader.join().unwrap_or_default(),
            stderr: err_reader.join().unwrap_or_default(),
        })
    }
}

/// Why a run that [`TRIM_LIMIT`] ended left its folders. Only cargo is ended: the xtask it started
/// may still be removing.
fn unfinished(what: &str) -> String {
    format!(
        "the {what} did not finish in {} minutes; its cargo was ended, but its removal may still be running: run lane free again later",
        TRIM_LIMIT.as_secs() / 60
    )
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

/// The first cargo lock file in a profile folder of the build folder `folder` that another
/// process holds: a cargo build runs there. `None` when no lock is held, none exists or the
/// folder is not there; a lock that cannot be tried is an error. No lock file is made.
pub fn held_cargo_lock(folder: &Path) -> Result<Option<PathBuf>, String> {
    for profile in profile_dirs(folder) {
        match hold_locks(&profile) {
            Ok(_) => {}
            Err(Held::Busy(lock)) => return Ok(Some(lock)),
            Err(Held::Failed(e)) => return Err(e),
        }
    }
    Ok(None)
}

fn is_real_dir(path: &Path) -> bool {
    fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_dir())
}

/// Why cargo's locks in a profile folder could not be held.
#[derive(Debug, PartialEq, Eq)]
enum Held {
    /// Another process holds the named one: a cargo build runs there.
    Busy(PathBuf),
    Failed(String),
}

/// Holds every cargo lock file that exists in `profile`, exclusively and without waiting, for as
/// long as the returned files live; a missing one is not made. One that is a symlink is never
/// opened.
fn hold_locks(profile: &Path) -> Result<Vec<fs::File>, Held> {
    let mut held = Vec::new();
    for name in CARGO_LOCKS {
        let path = profile.join(name);
        match fs::symlink_metadata(&path) {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => continue,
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
            .open(&path)
            .map_err(|e| Held::Failed(format!("open {}: {e}", path.display())))?;
        match file.try_lock() {
            Ok(()) => held.push(file),
            Err(fs::TryLockError::WouldBlock) => return Err(Held::Busy(path)),
            Err(fs::TryLockError::Error(e)) => {
                return Err(Held::Failed(format!("lock {}: {e}", path.display())));
            }
        }
    }
    Ok(held)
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
        inspect_error: Option<(PathBuf, &'static str)>,
        claim_on_announce: Option<PathBuf>,
        links: Vec<(PathBuf, PathBuf)>,
        markers: Vec<(PathBuf, Option<PathBuf>)>,
        held: Option<Result<bool, String>>,
        open: Option<Result<bool, String>>,
        fails: bool,
        /// Folders that hold no cargo build.
        unbuilt: Vec<PathBuf>,
        /// Folders that hold profile folders.
        output: Vec<PathBuf>,
        /// What the policy run reports.
        report: Freed,
        /// How xtask's build-empty ends and what it prints.
        emptied: Ran,
        acted: Cell<bool>,
        /// How many times the size was walked.
        walks: Cell<usize>,
        said: RefCell<Vec<String>>,
        ran: RefCell<Vec<(&'static str, PathBuf)>>,
        /// The argv of every build-empty run.
        argvs: RefCell<Vec<Vec<String>>>,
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
        fn canonical(&self, path: &Path) -> Result<Option<PathBuf>, String> {
            if let Some((_, why)) = self.inspect_error.as_ref().filter(|(p, _)| p == path) {
                return Err(why.to_string());
            }
            if let Some((_, to)) = self.links.iter().find(|(from, _)| from == path) {
                return Ok(Some(to.clone()));
            }
            Ok(self.present.iter().find(|p| *p == path).cloned())
        }
        fn owner(&self, folder: &Path) -> Result<Option<PathBuf>, String> {
            if self.claim_on_announce.as_deref() == Some(folder) && !self.said.borrow().is_empty() {
                return Ok(Some(PathBuf::from("/another/wt-x-mobile")));
            }
            if let Some((_, owner)) = self.markers.iter().find(|(p, _)| p == folder) {
                return Ok(owner.clone());
            }
            Ok((folder.file_name() == Some("hylla-build-wt-x".as_ref())).then(|| scope().lane))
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
        fn built_in(&self, folder: &Path) -> bool {
            !self.unbuilt.iter().any(|p| p == folder)
        }
        fn holds_output(&self, folder: &Path) -> bool {
            self.output.iter().any(|p| p == folder)
        }
        fn keep_newest(&self, folder: &Path) -> Result<Freed, String> {
            self.act("keep-newest", folder)
        }
        fn build_empty(&self, args: &[String]) -> Result<Ran, String> {
            self.argvs.borrow_mut().push(args.to_vec());
            if self.fails {
                return Err("xtask failed".to_owned());
            }
            Ok(self.emptied.clone())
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
            lane: PathBuf::from("/lanes/wt-x"),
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
            let folder = Path::new(&folder);
            let got = refuse(folder, lane, &roots())
                .or_else(|| collision(folder, &others).map(str::to_owned));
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
    fn free_and_after_land_use_only_the_registered_target() {
        let roots = ["/scratch/first", "/scratch/second"].map(PathBuf::from);
        let other = roots[0].join("hylla-build-wt-x");
        let registered = roots[1].join("hylla-build-wt-x");
        let scope = Scope {
            named: Some(registered.clone()),
            roots: roots.into(),
            ..scope()
        };
        let sibling = registered.with_file_name("hylla-build-wt-x-mobile");
        let foreign = PathBuf::from("/other/wt-x");
        for case in [
            "owned",
            "missing",
            "no registration",
            "unmarked",
            "foreign",
            "collision",
            "claimed sibling",
        ] {
            let mut scope = scope.clone();
            let mut present = vec![
                other.clone(),
                sibling.clone(),
                other.with_file_name("hylla-build-wt-x-mobile"),
            ];
            if case != "missing" {
                present.push(registered.clone());
            }
            let mut markers = Vec::new();
            let expected = match case {
                "owned" => vec![registered.clone(), sibling.clone()],
                "no registration" => {
                    scope.named = None;
                    vec![]
                }
                "collision" => {
                    scope.others.push("hylla-build-wt-x-mobile".into());
                    vec![registered.clone()]
                }
                "claimed sibling" => {
                    markers.push((sibling.clone(), Some(foreign.clone())));
                    vec![registered.clone()]
                }
                "unmarked" | "foreign" => {
                    markers.push((
                        registered.clone(),
                        (case == "foreign").then(|| foreign.clone()),
                    ));
                    vec![]
                }
                _ => vec![],
            };
            for (command, policy) in [
                ("free", Policy::KeepNewest),
                ("free", Policy::Empty),
                ("after land", POLICY),
            ] {
                let fake = Fake {
                    present: present.clone(),
                    markers: markers.clone(),
                    ..Fake::default()
                };
                if command == "free" {
                    free_lane(&fake, policy, &scope);
                } else {
                    after_land(&fake, Ok(scope.clone()), None, Done::All);
                }
                let paths: Vec<_> = fake.ran.into_inner().into_iter().map(|(_, p)| p).collect();
                let argvs = fake.argvs.into_inner();
                if policy == Policy::Empty && !expected.is_empty() {
                    assert_eq!(
                        argvs,
                        [build_empty_args(&expected).unwrap()],
                        "{command}: {case}"
                    );
                    assert!(paths.is_empty());
                } else {
                    assert_eq!(paths, expected, "{command}: {case}");
                    assert!(argvs.is_empty(), "{command}: {case}");
                }
            }
        }
    }

    #[test]
    fn inspection_failure_is_left_but_an_absent_sibling_does_not_collide() {
        let mut scope = scope();
        let base = scope.named.clone().unwrap();
        let sibling = base.with_file_name("hylla-build-wt-x-mobile");
        let other = scope.roots[1].join(sibling.file_name().unwrap());
        scope.others.push("hylla-build-wt-x-mobile".into());
        for policy in [Policy::KeepNewest, Policy::Empty] {
            for why in [None, Some("permission denied")] {
                for target in [&base, &sibling] {
                    let fake = Fake {
                        present: vec![base.clone(), other.clone()],
                        inspect_error: why.map(|e| (target.to_path_buf(), e)),
                        emptied: Ran {
                            code: Some(0),
                            stdout: format!("emptied {}: 0.0 GiB\n", base.display()),
                            ..Ran::default()
                        },
                        ..Fake::default()
                    };
                    let lines = free_lane(&fake, policy, &scope);
                    let left: Vec<_> = lines.into_iter().filter(|line| line.left).collect();
                    assert_eq!(
                        left,
                        why.map(|e| Line::left(target, e))
                            .into_iter()
                            .collect::<Vec<_>>()
                    );
                    let expected = if target == &base && why.is_some() {
                        vec![]
                    } else {
                        vec![base.clone()]
                    };
                    match policy {
                        Policy::KeepNewest => assert_eq!(
                            *fake.ran.borrow(),
                            expected
                                .iter()
                                .cloned()
                                .map(|p| ("keep-newest", p))
                                .collect::<Vec<_>>()
                        ),
                        Policy::Empty => assert_eq!(
                            *fake.argvs.borrow(),
                            if expected.is_empty() {
                                vec![]
                            } else {
                                vec![build_empty_args(&expected).unwrap()]
                            }
                        ),
                    }
                }
            }
        }
    }

    #[test]
    fn neither_policy_may_use_a_sibling_claimed_after_validation() {
        let scope = scope();
        let base = scope.named.clone().unwrap();
        let sibling = base.with_file_name("hylla-build-wt-x-mobile");
        let mut used_after_claim = Vec::new();
        for policy in [Policy::KeepNewest, Policy::Empty] {
            let fake = Fake {
                present: vec![base.clone(), sibling.clone()],
                claim_on_announce: Some(sibling.clone()),
                ..Fake::default()
            };
            free_lane(&fake, policy, &scope);
            if fake.owner(&sibling).unwrap().is_some()
                && (fake.ran.borrow().iter().any(|(_, p)| p == &sibling)
                    || fake
                        .argvs
                        .borrow()
                        .iter()
                        .flatten()
                        .any(|p| Path::new(p) == sibling))
            {
                used_after_claim.push(policy);
            }
        }
        assert!(used_after_claim.is_empty(), "{used_after_claim:?}");
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn handoff_rejects_an_intervening_holder_at_the_same_path() {
        let tmp = tempfile::tempdir().unwrap();
        let lock = tmp.path().join("lane.lock");
        let lane = Utf8Path::from_path(tmp.path()).unwrap();
        let caller = crate::lane_lock::hold_at(
            &lock,
            lane,
            &crate::lane_lock::Holder::me("free"),
            1,
            || unreachable!(),
            |_| unreachable!(),
        )
        .unwrap()
        .unwrap();
        let ((), received) = caller
            .handoff(lane.as_str(), &["build-trim"], |_| {
                crate::lane_lock::hold_at(
                    &lock,
                    lane,
                    &crate::lane_lock::Holder::me("cut --slot"),
                    1,
                    || unreachable!(),
                    |_| unreachable!(),
                )
                .unwrap()
                .unwrap();
            })
            .unwrap();
        assert_eq!(
            received.unwrap_err().to_string(),
            "cleanup lane changed hands"
        );
        assert!(
            caller
                .handoff(lane.as_str(), &["build-trim"], |_| panic!("stale scope"))
                .is_err()
        );
    }

    #[cfg(target_os = "macos")]
    #[test]
    fn real_cargo_passes_the_request_pipe_to_the_worker() {
        use std::process::Command;
        const CHILD: &str = "LANE_FIXTURE_HANDOFF_LOCK";
        if let Some(lock) = std::env::var_os(CHILD) {
            let lock = Path::new(&lock);
            assert_eq!(lock, std::env::current_dir().unwrap().join("fixture.lock"));
            let mut input = [0; 32];
            let ok = std::io::Read::read_exact(&mut std::io::stdin(), &mut input).is_ok()
                && input == [7; 32];
            assert_eq!(ok, std::env::var_os("LANE_FIXTURE_EXPECT_HELD").is_some());
            println!("handoff observed {}", if ok { "held" } else { "refused" });
            return;
        }
        let tmp = tempfile::tempdir().unwrap();
        let dir = fs::canonicalize(tmp.path()).unwrap();
        let lock = dir.join("fixture.lock");
        fs::create_dir(dir.join("src")).unwrap();
        fs::write(
            dir.join("Cargo.toml"),
            "[package]\nname='handoff'\nversion='0.0.0'\nedition='2024'\n[workspace]\n",
        )
        .unwrap();
        fs::write(dir.join("src/main.rs"), r#"fn main() {
            use std::os::unix::process::CommandExt;
            panic!("{}", std::process::Command::new(std::env::args_os().nth(1).unwrap())
                .args(["--nocapture", "--exact", "free::tests::real_cargo_passes_the_request_pipe_to_the_worker"]).exec());
        }"#).unwrap();
        for held in [true, false] {
            let (input, mut writer) = std::io::pipe().unwrap();
            if held {
                std::io::Write::write_all(&mut writer, &[7; 32]).unwrap();
            }
            drop(writer);
            let mut cmd = Command::new(env!("CARGO"));
            cmd.current_dir(&dir)
                .args(["run", "--offline", "--quiet", "--"])
                .arg(std::env::current_exe().unwrap())
                .env(CHILD, &lock)
                .env("CARGO_HOME", dir.join("cargo-home"))
                .env("CARGO_TARGET_DIR", dir.join("target"))
                .env_remove("RUSTC_WRAPPER")
                .env_remove("LANE_FIXTURE_EXPECT_HELD");
            if held {
                cmd.env("LANE_FIXTURE_EXPECT_HELD", "1");
            }
            let observed = dir.join("observed");
            let mut child = cmd
                .stdin(input)
                .stdout(fs::File::create(&observed).unwrap())
                .spawn()
                .unwrap();
            let start = Instant::now();
            assert!(
                wait_bounded(
                    &mut child,
                    Duration::from_secs(60),
                    &mut || std::thread::sleep(Duration::from_millis(20)),
                    &mut || start.elapsed()
                )
                .unwrap()
            );
            assert!(child.wait().unwrap().success());
            let output = fs::read_to_string(observed).unwrap();
            assert!(
                output.contains(if held {
                    "handoff observed held"
                } else {
                    "handoff observed refused"
                }),
                "{output}"
            );
        }
    }

    #[test]
    fn worker_rechecks_registration_collision_and_sibling_marker() {
        let scope = scope();
        let base = scope.named.clone().unwrap();
        let sibling = base.with_file_name("hylla-build-wt-x-mobile");
        let targets = std::slice::from_ref(&sibling);
        for case in ["valid", "unregistered", "collision", "claimed"] {
            let mut now = scope.clone();
            let mut edge = Fake {
                present: vec![base.clone(), sibling.clone()],
                ..Fake::default()
            };
            match case {
                "unregistered" => now.named = None,
                "collision" => now.others.push("hylla-build-wt-x-mobile".into()),
                "claimed" => edge
                    .markers
                    .push((sibling.clone(), Some(scope.lane.clone()))),
                _ => {}
            }
            assert_eq!(
                verify_targets(&edge, &base, targets, &now).is_ok(),
                case == "valid",
                "{case}"
            );
        }
    }

    #[test]
    fn only_missing_entries_read_as_absent() {
        let tmp = tempfile::tempdir().unwrap();
        let edge = RealEdge {
            worker: None,
            main: Utf8Path::new("/unused"),
        };
        let entry = |name: &str| tmp.path().join(name);
        fs::write(entry("file"), b"").unwrap();
        std::os::unix::fs::symlink("loop", entry("loop")).unwrap();
        std::os::unix::fs::symlink("missing", entry("dangling")).unwrap();
        for name in ["loop", "dangling", "file", "file/child"] {
            assert!(edge.canonical(&entry(name)).is_err(), "{name}");
        }
        assert_eq!(edge.canonical(&entry("missing")), Ok(None));
    }

    #[test]
    fn each_found_folder_of_the_lane_is_freed_and_nothing_else_is_touched() {
        let own = PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-x");
        let tauri = PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-x-tauri");
        let link = PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-x-mobile");
        let elsewhere = PathBuf::from("/elsewhere/hylla-build-wt-x");
        let other = PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-y");
        let outside = Scope {
            named: Some(elsewhere.clone()),
            ..scope()
        };
        for policy in [Policy::KeepNewest, Policy::Empty] {
            let fake = Fake {
                present: vec![own.clone(), tauri.clone(), other.clone(), elsewhere.clone()],
                links: vec![(link.clone(), other.clone())],
                ..Fake::default()
            };
            let mut lines = free_lane(&fake, policy, &outside);
            assert!(fake.ran.borrow().is_empty() && fake.argvs.borrow().is_empty());
            lines.extend(free_lane(&fake, policy, &scope()));
            let texts: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
            assert!(
                texts
                    .iter()
                    .any(|t| t.contains("hylla-build-wt-x-mobile left: it leads to")),
                "{policy:?} {texts:#?}"
            );
            assert!(
                texts
                    .iter()
                    .any(|t| t
                        .contains("/elsewhere/hylla-build-wt-x left: it is not directly inside")),
                "{policy:?} {texts:#?}"
            );
            let freed: Vec<PathBuf> = match policy {
                Policy::KeepNewest => fake.ran.borrow().iter().map(|(_, p)| p.clone()).collect(),
                Policy::Empty => {
                    let argvs = fake.argvs.borrow();
                    assert_eq!(argvs.len(), 1, "one build-empty run for every folder");
                    argvs[0][7..argvs[0].len() - 2]
                        .iter()
                        .map(PathBuf::from)
                        .collect()
                }
            };
            assert_eq!(freed, vec![own.clone(), tauri.clone()], "{policy:?}");
        }
    }

    #[test]
    fn the_empty_policy_runs_xtask_build_empty_with_this_exact_argv() {
        let own = PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-x");
        let mobile = PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-x-mobile");
        let fake = Fake {
            present: vec![own, mobile],
            ..Fake::default()
        };
        free_lane(&fake, Policy::Empty, &scope());
        assert_eq!(
            *fake.argvs.borrow(),
            vec![vec![
                "run",
                "--locked",
                "--quiet",
                "--package",
                "xtask",
                "--",
                "build-empty",
                "/Volumes/HyllaBuild/hylla-build-wt-x",
                "/Volumes/HyllaBuild/hylla-build-wt-x-mobile",
                "--delete",
                "--skip-busy",
            ]]
        );
        assert_eq!(
            *fake.said.borrow(),
            vec!["freeing build output of wt-x: emptying 2 folder(s)…".to_owned()]
        );
        assert!(fake.ran.borrow().is_empty(), "no trim runs");
        assert_eq!(fake.walks.get(), 0, "no size walk");
    }

    #[test]
    fn build_empties_verdicts_become_one_line_per_folder() {
        let own = "/Volumes/HyllaBuild/hylla-build-wt-x";
        let line = |text: &str, left: bool| Line {
            text: text.replace("OWN", own),
            left,
        };
        // (case, exit, stdout, stderr, the lines)
        type Case<'a> = (&'a str, Option<i32>, &'a str, &'a str, Vec<Line>);
        let cases: Vec<Case> = vec![
            (
                "emptied",
                Some(0),
                "emptied OWN: 3.4 GiB\nfreed 3.4 GiB in all; 0 skipped as busy\n",
                "",
                vec![line(
                    "build output: OWN freed 3.4 GiB (emptied by xtask build-empty)",
                    false,
                )],
            ),
            (
                "a stray removed whole",
                Some(0),
                "removed OWN: 0.2 GiB\nfreed 0.2 GiB in all; 0 skipped as busy\n",
                "",
                vec![line(
                    "build output: OWN freed 0.2 GiB (removed whole by xtask build-empty)",
                    false,
                )],
            ),
            (
                "skipped as busy",
                Some(0),
                "skipped OWN: files are open in it (pids 7)\nfreed 0.0 GiB in all; 1 skipped as busy\n",
                "",
                vec![line(
                    "build output: OWN left: xtask build-empty skipped it as busy: files are open in it (pids 7)",
                    true,
                )],
            ),
            (
                "refused",
                Some(77),
                "refused OWN: OWN/x is on another volume\nfreed 0.0 GiB in all; 0 skipped as busy\n",
                "",
                vec![line(
                    "build output: OWN left: xtask build-empty refused it: OWN/x is on another volume",
                    true,
                )],
            ),
            (
                "failed on I/O",
                Some(1),
                "failed OWN: could not list it: eio\nfreed 0.0 GiB in all; 0 skipped as busy\n",
                "",
                vec![line(
                    "build output: OWN left: xtask build-empty failed on it: could not list it: eio",
                    true,
                )],
            ),
            (
                "refused off macOS",
                Some(77),
                "refused --delete: the build volumes are on a Mac; nothing judged, removed or logged\n",
                "",
                vec![
                    line(
                        "build output: OWN left: xtask build-empty printed no line for it (exit 77)",
                        true,
                    ),
                    line(
                        "build output: xtask build-empty: refused --delete: the build volumes are on a Mac; nothing judged, removed or logged",
                        true,
                    ),
                ],
            ),
            (
                "a note on a run that passed",
                Some(0),
                "moved the log aside\nemptied OWN: 1.0 GiB\n",
                "",
                vec![
                    line(
                        "build output: OWN freed 1.0 GiB (emptied by xtask build-empty)",
                        false,
                    ),
                    line(
                        "build output: xtask build-empty: moved the log aside",
                        false,
                    ),
                ],
            ),
            (
                "xtask did not build",
                Some(101),
                "",
                "error[E0425]: x\nerror: could not compile `xtask`\n\n",
                vec![
                    line(
                        "build output: OWN left: xtask build-empty printed no line for it (exit 101)",
                        true,
                    ),
                    line(
                        "build output: xtask build-empty (exit 101): error: could not compile `xtask`",
                        true,
                    ),
                ],
            ),
            (
                "ended by a signal",
                None,
                "",
                "",
                vec![line(
                    "build output: OWN left: xtask build-empty printed no line for it (a signal ended it)",
                    true,
                )],
            ),
            (
                "failed after printing a successful folder verdict",
                Some(1),
                "emptied OWN: 1.0 GiB\n",
                "",
                vec![
                    line(
                        "build output: OWN freed 1.0 GiB (emptied by xtask build-empty)",
                        false,
                    ),
                    line("build output: xtask build-empty failed (exit 1)", true),
                ],
            ),
        ];
        for (case, code, stdout, stderr, want) in cases {
            let fake = Fake {
                present: vec![PathBuf::from(own)],
                emptied: Ran {
                    code,
                    stdout: stdout.replace("OWN", own),
                    stderr: stderr.to_owned(),
                },
                ..Fake::default()
            };
            assert_eq!(free_lane(&fake, Policy::Empty, &scope()), want, "{case}");
        }
    }

    #[test]
    fn a_build_empty_that_did_not_run_leaves_each_folder_and_names_why() {
        let own = PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-x");
        let tauri = PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-x-tauri");
        let fake = Fake {
            present: vec![own.clone(), tauri.clone()],
            fails: true,
            ..Fake::default()
        };
        assert_eq!(
            free_lane(&fake, Policy::Empty, &scope()),
            vec![
                Line::left(&own, "xtask failed"),
                Line::left(&tauri, "xtask failed")
            ]
        );
    }

    #[test]
    fn a_lane_with_no_build_folder_says_so_in_one_line() {
        for policy in [Policy::KeepNewest, Policy::Empty] {
            let fake = Fake::default();
            let lines = free_lane(&fake, policy, &scope());
            assert_eq!(
                lines,
                vec![Line {
                    text: "build output: no build folder of wt-x to free".to_owned(),
                    left: false,
                }],
                "{policy:?}"
            );
            assert!(fake.argvs.borrow().is_empty(), "{policy:?}");
        }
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
            let fake = Fake {
                present: vec![own.clone()],
                held: held.clone(),
                open: open.clone(),
                ..Fake::default()
            };
            let lines = free_lane(&fake, Policy::KeepNewest, &scope());
            assert_eq!(
                lines,
                vec![Line {
                    text: format!("build output: {} left: {why}", own.display()),
                    left: true,
                }],
                "{case}"
            );
            assert!(fake.ran.borrow().is_empty(), "{case}");
        }
    }

    #[test]
    fn keep_newest_trims_each_folder_and_the_line_names_what_was_freed() {
        let own = PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-x");
        let word = KEEP_NEWEST_WORD;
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
        for (case, report, tail, left, walks) in &reports {
            let fake = Fake {
                present: vec![own.clone()],
                report: report.clone(),
                ..Fake::default()
            };
            let lines = free_lane(&fake, Policy::KeepNewest, &scope());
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
                "{case}"
            );
            assert_eq!(
                *fake.ran.borrow(),
                vec![("keep-newest", own.clone())],
                "{case}"
            );
            assert_eq!(fake.walks.get(), *walks, "{case}: one size walk at most");
            assert_eq!(
                *fake.said.borrow(),
                vec!["freeing build output of wt-x: trimming 1 folder(s)…".to_owned()],
                "{case}"
            );
        }
    }

    #[test]
    fn nothing_is_announced_when_no_folder_passes_the_path_rule() {
        for policy in [Policy::KeepNewest, Policy::Empty] {
            let fake = Fake {
                present: vec![PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-y")],
                ..Fake::default()
            };
            free_lane(&fake, policy, &scope());
            assert!(fake.said.borrow().is_empty(), "{policy:?}");
            assert!(fake.argvs.borrow().is_empty(), "{policy:?}");
        }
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
            assert_eq!(fake.ran.borrow().len() + fake.argvs.borrow().len(), 1);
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
            assert!(kept.ran.borrow().is_empty() && kept.argvs.borrow().is_empty());
        }
    }

    #[test]
    fn keep_newest_trims_nothing_in_a_folder_with_no_cargo_build_and_says_so() {
        let own = PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-x");
        let mobile = PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-x-mobile");
        let empty = format!(
            "build output: {} holds no cargo build (no .rustc_info.json), so there is nothing to trim; 3 MiB",
            own.display()
        );
        // (case, build-trim fails, the line for the built folder, left)
        let cases = [
            (
                "the built folder is trimmed",
                false,
                format!(
                    "build output: {} {KEEP_NEWEST_WORD}; 1 MiB left",
                    mobile.display()
                ),
                false,
            ),
            (
                "a real failure of build-trim is still left",
                true,
                format!("build output: {} left: xtask failed", mobile.display()),
                true,
            ),
        ];
        for (case, fails, built, left) in cases {
            let fake = Fake {
                present: vec![own.clone(), mobile.clone()],
                unbuilt: vec![own.clone()],
                fails,
                ..Fake::default()
            };
            let lines = free_lane(&fake, Policy::KeepNewest, &scope());
            let want = vec![
                Line {
                    text: empty.clone(),
                    left: false,
                },
                Line { text: built, left },
            ];
            assert_eq!(lines, want, "{case}");
            assert_eq!(
                *fake.ran.borrow(),
                vec![("keep-newest", mobile.clone())],
                "{case}: build-trim never runs on the folder with no build"
            );
        }
    }

    #[test]
    fn only_a_marked_file_reads_as_a_cargo_build() {
        let edge = RealEdge {
            worker: None,
            main: Utf8Path::new("/nowhere"),
        };
        // (case, how the mark is made, built)
        type Make = fn(&Path);
        let cases: [(&str, Make, bool); 4] = [
            (
                "the mark as a file",
                |t| touch(&t.join(BUILD_FOLDER_MARK)),
                true,
            ),
            (
                "no mark: emptied",
                |t| touch(&t.join("CACHEDIR.TAG")),
                false,
            ),
            (
                "the mark as a folder",
                |t| fs::create_dir_all(t.join(BUILD_FOLDER_MARK)).expect("dir"),
                false,
            ),
            (
                "the mark as a link",
                |t| {
                    touch(&t.join("real"));
                    std::os::unix::fs::symlink(t.join("real"), t.join(BUILD_FOLDER_MARK))
                        .expect("link");
                },
                false,
            ),
        ];
        for (case, make, built) in cases {
            let tmp = tempfile::tempdir().expect("tmp");
            make(tmp.path());
            assert_eq!(edge.built_in(tmp.path()), built, "{case}");
        }
    }

    #[test]
    fn keep_newest_leaves_a_folder_with_no_mark_but_build_output_and_names_build_empty() {
        let own = PathBuf::from("/Volumes/HyllaBuild/hylla-build-wt-x");
        // (case, holds profile folders, the line, left)
        let cases = [
            (
                "emptied: nothing to trim",
                false,
                format!(
                    "build output: {} holds no cargo build (no .rustc_info.json), so there is nothing to trim; 3 MiB",
                    own.display()
                ),
                false,
            ),
            (
                "partly filled after an emptying: left",
                true,
                format!(
                    "build output: {} left: no .rustc_info.json but build output present, which build-trim refuses; nothing trimmed",
                    own.display()
                ),
                true,
            ),
        ];
        for (case, output, text, left) in cases {
            let fake = Fake {
                present: vec![own.clone()],
                unbuilt: vec![own.clone()],
                output: if output {
                    vec![own.clone()]
                } else {
                    Vec::new()
                },
                ..Fake::default()
            };
            let lines = free_lane(&fake, Policy::KeepNewest, &scope());
            assert_eq!(lines, vec![Line { text, left }], "{case}");
            assert!(
                fake.ran.borrow().is_empty(),
                "{case}: build-trim never runs"
            );
        }
    }

    #[test]
    fn only_a_profile_folder_reads_as_build_output() {
        let edge = RealEdge {
            worker: None,
            main: Utf8Path::new("/nowhere"),
        };
        // (case, the files made, holds output)
        let cases: [(&str, &[&str], bool); 4] = [
            ("emptied", &["CACHEDIR.TAG", ".hylla-build-owner"], false),
            ("a debug profile", &["debug/deps/libx.rlib"], true),
            (
                "a target triple's profile",
                &[
                    "aarch64-apple-darwin/debug/deps/x",
                    "aarch64-apple-darwin/debug/.fingerprint/x",
                ],
                true,
            ),
            ("a loose folder", &["notes/x"], false),
        ];
        for (case, files, output) in cases {
            let tmp = tempfile::tempdir().expect("tmp");
            for f in files {
                touch(&tmp.path().join(f));
            }
            assert_eq!(edge.holds_output(tmp.path()), output, "{case}");
        }
    }

    #[test]
    fn a_run_past_the_limit_says_its_removal_may_still_run() {
        assert_eq!(
            unfinished("emptying"),
            "the emptying did not finish in 5 minutes; its cargo was ended, but its removal may still be running: run lane free again later"
        );
    }

    fn touch(path: &Path) {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).expect("parent");
        }
        fs::write(path, b"x").expect("write");
    }

    #[test]
    fn a_held_cargo_lock_reads_as_busy_and_a_check_makes_no_lock_file() {
        let tmp = tempfile::tempdir().expect("tmp");
        let t = tmp.path();
        touch(&t.join(BUILD_FOLDER_MARK));
        touch(&t.join("debug/deps/libx.rlib"));
        let edge = RealEdge {
            worker: None,
            main: Utf8Path::new("/nowhere"),
        };
        assert_eq!(edge.cargo_holds(t), Ok(false));
        for name in CARGO_LOCKS {
            assert!(
                !t.join("debug").join(name).exists(),
                "{name}: a check makes none"
            );
        }
        touch(&t.join("debug/.cargo-lock"));
        assert_eq!(edge.cargo_holds(t), Ok(false));
        let lock = fs::File::open(t.join("debug/.cargo-lock")).expect("open");
        lock.try_lock().expect("the test holds the lock");
        assert_eq!(edge.cargo_holds(t), Ok(true));
        drop(lock);
        assert_eq!(edge.cargo_holds(t), Ok(false));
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
