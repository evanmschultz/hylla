//! The typed, exact parse of the main checkout's untracked `.hylla/heavy-queue.toml`.
//!
//! Every key but the three `fixture_*` keys, `git_common_dir`, the admission limits,
//! `max_run_secs`, `waiting_limit_secs`, `open_files`, `run_env`, `durability` and the operator
//! tables (`[operators]` and `[operator_jobs]`, see [`super::operator_job`]) is required and no
//! other key is allowed. Every path is absolute with no `..` part: a relative path would mean a
//! different place to each reader, so it is refused, never resolved. No path lies in a `.cargo`
//! or `.rustup` folder: those are a Cargo or rustup home, most often the operator's, whose
//! binaries, proxies and config neither the service nor its jobs may use. Two exceptions hold.
//! `fixture_rustc` may name a binary inside one installed toolchain,
//! `.rustup/toolchains/<name>/`: that compiler distribution is a read-only tool input, not
//! personal state, and only its exact configured path is used. Under `run_env = "operator"` the
//! `cargo` program and the `PATH` folders may lie in a Cargo or rustup home, since such a run
//! uses the operator's own.

use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use super::operator_job::{self, OperatorJob};
use super::request::{valid_holder, valid_key};

/// The config file, relative to the main checkout.
pub const CONFIG_FILE: &str = ".hylla/heavy-queue.toml";

/// ci-job names the config may never list: they reach every job, or need a scratch root the
/// service does not give.
pub const EXCLUDED_CI_JOBS: [&str; 4] = ["all", "changed", "e2e", "e2e-full"];

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The build volume every admitted build folder lies under.
    pub disk: PathBuf,
    /// Free space on `disk` below which nothing is admitted.
    pub floor_gib: u64,
    /// The gate's end-to-end marker file; no run starts while it exists.
    pub gate_marker: PathBuf,
    /// The service's own folder: socket, run store and audit log.
    pub state_dir: PathBuf,
    /// The child's whole `PATH`, a list of absolute folders.
    pub path: String,
    /// The cargo program every cargo run starts.
    pub cargo: PathBuf,
    /// The folder that holds the `playwright` and `knip` programs.
    pub node_bin: PathBuf,
    /// The ci-job names a request may run.
    pub ci_jobs: Vec<String>,
    /// Each holder's one worktree, by its canonical path. A path that resolves elsewhere, through
    /// a link (`/tmp` for `/private/tmp`), binds no checkout: every request from that holder is
    /// refused.
    pub holders: BTreeMap<String, PathBuf>,
    /// Each holder's notice destination. A request never names one, so a submit cannot send a
    /// notice anywhere its holder is not assigned.
    pub notices: BTreeMap<String, Assignment>,
    /// The pinned 1.99.0 rustc the fixture runner builds with. Optional, since only a fixture
    /// runner reads it, and the fixture job is never made without it; never looked up through
    /// `PATH`.
    #[serde(default)]
    pub fixture_rustc: Option<PathBuf>,
    /// The reviewed SHA-256 of the pinned rustc, as 64 lowercase hex digits. The fixture job is
    /// never made without it and refuses a rustc whose bytes give another digest.
    #[serde(default)]
    pub fixture_rustc_sha256: Option<String>,
    /// The reviewed SHA-256 of the cargo beside the pinned rustc, held to the same rules as
    /// `fixture_rustc_sha256`.
    #[serde(default)]
    pub fixture_cargo_sha256: Option<String>,
    /// The repository's common git folder, which the facts reader trusts as a root. Optional:
    /// when the main checkout's `.git` is a folder, that folder is the common git folder, and
    /// this, when set, must be it. When `.git` is a file (a bare repository whose worktree the
    /// main checkout is), only this names the common folder, since git metadata never nominates
    /// a root it is read from; without it such a layout admits nothing.
    #[serde(default)]
    pub git_common_dir: Option<PathBuf>,
    /// The most runs admitted at once, the plain heavy-run locks counted among them: 1 to 16.
    #[serde(default = "default_max_runs")]
    pub max_runs: u32,
    /// The 1-minute load average at or over which nothing is admitted.
    #[serde(default = "default_max_load_1m")]
    pub max_load_1m: u32,
    /// How long an ordinary run may run, in seconds: [`MAX_RUN_SECS_MIN`] to
    /// [`MAX_RUN_SECS_MAX`]. Absent means no limit. At the limit the run's owner sends the run's
    /// group its one SIGTERM, and one SIGKILL after the grace if the run is still the service's
    /// unreaped child ([`super::command_runner`]).
    #[serde(default)]
    pub max_run_secs: Option<u64>,
    /// How long a slot claim the scheduler's tick would free by itself may wait for its run's
    /// processes to end, in seconds: [`WAITING_LIMIT_SECS_MIN`] to [`WAITING_LIMIT_SECS_MAX`],
    /// [`DEFAULT_WAITING_LIMIT_SECS`] when absent. It bounds a run a restart left and a run kept
    /// for its group, counted from the end its record names. Past it the claim counts as lost for
    /// admission only: nothing is signalled or freed, and the tick still frees it once its proof
    /// holds. A binary older than this key refuses a config that names it, as an unknown field:
    /// add the key only after the binary swap.
    #[serde(default = "default_waiting_limit_secs")]
    pub waiting_limit_secs: u64,
    /// The least soft limit on open files every run and operator job starts with:
    /// [`OPEN_FILES_MIN`] to [`OPEN_FILES_MAX`], [`DEFAULT_OPEN_FILES`] when absent. The service
    /// (`heavy serve`) raises its own soft limit to it at start when lower, before anything spawns,
    /// and never lowers one, so a run gets at least this value and a shell with a higher soft limit
    /// passes that on. A binary older than this key refuses a config that names it, as an unknown
    /// field: add the key only after the binary swap.
    #[serde(default = "default_open_files")]
    pub open_files: u64,
    /// What a run's environment is: sealed unless the operator's config says otherwise.
    #[serde(default)]
    pub run_env: RunEnv,
    /// Whether the service's syncs reach the drive: [`Durability::Full`] unless the config says
    /// otherwise. `heavy serve` prints a LIMIT line at start when it is not full.
    #[serde(default)]
    pub durability: Durability,
    /// Each operator's notice destination. An operator is a requester of operator jobs that gets
    /// a secret file as a holder does but is bound to no worktree; a name is a holder or an
    /// operator, never both. Only under `run_env = "operator"`.
    #[serde(default)]
    pub operators: BTreeMap<String, Assignment>,
    /// The jobs the operator's config declares whole, by name. Only under
    /// `run_env = "operator"`.
    #[serde(default)]
    pub operator_jobs: BTreeMap<String, OperatorJob>,
}

/// The run count a config that names none gets.
pub const DEFAULT_MAX_RUNS: u32 = 4;
/// How long the gate marker holds ordinary admission when no operator job declares it as its
/// marker: a gate round of up to three hours, plus the default held limit of one hour.
pub const DEFAULT_GATE_MARKER_LIMIT_SECS: u64 = 4 * 3600;
/// The load limit a config that names none gets: this Mac's 1-minute load sits near 37 with the
/// gate and one app build running, so a lower limit would admit nothing.
pub const DEFAULT_MAX_LOAD_1M: u32 = 48;

/// The shortest `max_run_secs` a config may set: a shorter limit would stop an honest build.
pub const MAX_RUN_SECS_MIN: u64 = 60;
/// The longest `max_run_secs` a config may set: one day.
pub const MAX_RUN_SECS_MAX: u64 = 86_400;

/// The waiting limit a config that names none gets: one hour.
pub const DEFAULT_WAITING_LIMIT_SECS: u64 = 3_600;
/// The shortest `waiting_limit_secs` a config may set: a shorter one counts a run whose group is
/// still ending as lost.
pub const WAITING_LIMIT_SECS_MIN: u64 = 60;
/// The longest `waiting_limit_secs` a config may set: one day.
pub const WAITING_LIMIT_SECS_MAX: u64 = 86_400;

/// The open-files limit a config that names none gets: enough for a gate round's tests, which
/// fail with "Too many open files" under macOS's default soft limit of 256.
pub const DEFAULT_OPEN_FILES: u64 = 65_536;
/// The smallest `open_files` a config may set: a lower one leaves runs near macOS's default of
/// 256, too few for the gate's tests.
pub const OPEN_FILES_MIN: u64 = 1_024;
/// The largest `open_files` a config may set. The kernel's per-process maximum is often lower;
/// the service then refuses to start and says so.
pub const OPEN_FILES_MAX: u64 = 1_048_576;

fn default_max_runs() -> u32 {
    DEFAULT_MAX_RUNS
}

fn default_max_load_1m() -> u32 {
    DEFAULT_MAX_LOAD_1M
}

fn default_waiting_limit_secs() -> u64 {
    DEFAULT_WAITING_LIMIT_SECS
}

fn default_open_files() -> u64 {
    DEFAULT_OPEN_FILES
}

/// What a run's environment is.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum RunEnv {
    /// An owned, empty home, Cargo home and temporary folder, and no network. No repository job
    /// qualifies under it until verified offline dependency inputs exist.
    #[default]
    Sealed,
    /// The operator's own home, Cargo home, toolchain and network, as a plain heavy-run gives:
    /// nothing is sealed.
    Operator,
}

impl RunEnv {
    /// The word a config writes for it, and an audit line shows.
    pub fn word(self) -> &'static str {
        match self {
            RunEnv::Sealed => "sealed",
            RunEnv::Operator => "operator",
        }
    }
}

/// Whether the service's syncs of its files and folders reach the drive.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum Durability {
    /// Every sync reaches the drive, so a crash or a power loss keeps each record whole.
    #[default]
    Full,
    /// No sync reaches the drive. On macOS a sync flushes the whole drive and stalls every other
    /// writer on it, so a test's service, whose state folder is thrown away, skips them. A crash
    /// or a power loss can lose or tear its state.
    TestsSkip,
}

impl Durability {
    /// The word a config writes for it, and the start line shows.
    pub fn word(self) -> &'static str {
        match self {
            Durability::Full => "full",
            Durability::TestsSkip => "tests-skip",
        }
    }
}

/// Where a holder's run notices go: the session addressed and the card they are written on.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assignment {
    pub session: String,
    pub card: String,
}

impl Config {
    /// Parses and checks the text of [`CONFIG_FILE`]. The error says what is wrong.
    pub fn parse(text: &str) -> Result<Self, String> {
        let config: Config = toml::from_str(text)
            .map_err(|e| format!("cannot be parsed ({})", e.to_string().trim_end()))?;
        config.validate()?;
        Ok(config)
    }

    /// Runs [`Config::parse`]'s checks on a config built in code, such as the one
    /// `heavy serve-fixture` makes for its own folders.
    pub(super) fn checked(self) -> Result<Self, String> {
        self.validate()?;
        Ok(self)
    }

    /// How old the gate marker may grow and still hold ordinary admission, in seconds: the largest
    /// `max_secs` plus `held_limit_secs` among the operator jobs whose marker is `gate_marker`, or
    /// [`DEFAULT_GATE_MARKER_LIMIT_SECS`] when no job's marker is. Every job has a `max_secs` once
    /// the config is checked; [`operator_job::MAX_SECS_MAX`] stands in only for a config built in
    /// code and never checked. Every term is checked at load, so the sum is at most two days.
    pub fn gate_marker_limit_secs(&self) -> u64 {
        self.operator_jobs
            .values()
            .filter(|job| job.marker.as_deref() == Some(self.gate_marker.as_path()))
            .map(|job| {
                job.max_secs
                    .unwrap_or(operator_job::MAX_SECS_MAX)
                    .saturating_add(job.held_limit_secs)
            })
            .max()
            .unwrap_or(DEFAULT_GATE_MARKER_LIMIT_SECS)
    }

    /// Where the notices of `name`'s runs go: a holder's `[notices]` assignment or an operator's
    /// `[operators]` one.
    pub fn assignment(&self, name: &str) -> Option<&Assignment> {
        self.notices.get(name).or_else(|| self.operators.get(name))
    }

    /// Checks the cargo program or a `PATH` folder. A sealed run uses no Cargo or rustup home, so
    /// neither may lie in one; an operator run uses the operator's own, so either may.
    fn check_tool(&self, key: &str, path: &Path) -> Result<(), String> {
        match self.run_env {
            RunEnv::Sealed => check_path(key, path),
            // MARK(run-service-runs-are-not-sealed-under-run-env-operator-2026-11-21): the
            // operator's own home, Cargo home and network; nothing is sealed.
            RunEnv::Operator => check_path_with(key, path, |_| None),
        }
    }

    fn validate(&self) -> Result<(), String> {
        for (key, path) in [
            ("disk", &self.disk),
            ("gate_marker", &self.gate_marker),
            ("state_dir", &self.state_dir),
            ("node_bin", &self.node_bin),
        ] {
            check_path(key, path)?;
        }
        self.check_tool("cargo", &self.cargo)?;
        if let Some(common) = &self.git_common_dir {
            check_path("git_common_dir", common)?;
        }
        if !(1..=16).contains(&self.max_runs) {
            return Err(format!(
                "has `max_runs` {}, which is not a whole number from 1 to 16",
                self.max_runs
            ));
        }
        if self.max_load_1m == 0 {
            return Err("has `max_load_1m` 0, which admits nothing".into());
        }
        if let Some(secs) = self.max_run_secs
            && !(MAX_RUN_SECS_MIN..=MAX_RUN_SECS_MAX).contains(&secs)
        {
            return Err(format!(
                "has `max_run_secs` {secs}, which is not {MAX_RUN_SECS_MIN} to \
                 {MAX_RUN_SECS_MAX}; leave it out for no limit"
            ));
        }
        if !(WAITING_LIMIT_SECS_MIN..=WAITING_LIMIT_SECS_MAX).contains(&self.waiting_limit_secs) {
            return Err(format!(
                "has `waiting_limit_secs` {}, which is not a whole number from \
                 {WAITING_LIMIT_SECS_MIN} to {WAITING_LIMIT_SECS_MAX}; leave it out for \
                 {DEFAULT_WAITING_LIMIT_SECS}",
                self.waiting_limit_secs
            ));
        }
        if !(OPEN_FILES_MIN..=OPEN_FILES_MAX).contains(&self.open_files) {
            return Err(format!(
                "has `open_files` {}, which is not a whole number from {OPEN_FILES_MIN} to \
                 {OPEN_FILES_MAX}; leave it out for {DEFAULT_OPEN_FILES}",
                self.open_files
            ));
        }
        if let Some(rustc) = &self.fixture_rustc {
            if rustc.as_os_str().as_encoded_bytes().contains(&0) {
                return Err(format!(
                    "has `fixture_rustc` {:?}, which contains a NUL byte",
                    rustc.display()
                ));
            }
            check_tool_path("fixture_rustc", rustc)?;
        }
        for (key, digest) in [
            ("fixture_rustc_sha256", &self.fixture_rustc_sha256),
            ("fixture_cargo_sha256", &self.fixture_cargo_sha256),
        ] {
            if let Some(digest) = digest
                && !valid_sha256(digest)
            {
                return Err(format!(
                    "has `{key}` {digest:?}, which is not a SHA-256 of exactly 64 lowercase hex \
                     digits"
                ));
            }
        }
        if self.path.is_empty() {
            return Err("has an empty `path`".into());
        }
        for entry in self.path.split(':') {
            self.check_tool("path", Path::new(entry))?;
        }
        // The gate's guard suites need Python 3.14 found first.
        if !self
            .path
            .split(':')
            .next()
            .is_some_and(|first| first.contains("python@3.14"))
        {
            return Err(
                "has a `path` whose first folder is not Python 3.14's (python@3.14)".into(),
            );
        }
        for name in &self.ci_jobs {
            if !valid_job_name(name) {
                return Err(format!(
                    "has the ci-job name {name:?}, which is not a job name"
                ));
            }
            if EXCLUDED_CI_JOBS.contains(&name.as_str()) {
                return Err(format!(
                    "lists the ci-job {name:?}, which the queue never runs"
                ));
            }
        }
        // A `Path` compares by components, so a `.` part or a doubled or trailing slash hides no
        // duplicate. The filesystem is not read here: the facts reader refuses holders whose
        // paths resolve to one canonical folder.
        let mut seen: BTreeMap<&Path, &str> = BTreeMap::new();
        for (holder, checkout) in &self.holders {
            if !valid_holder(holder) {
                return Err(format!(
                    "has the holder {holder:?}, which is not 1 to 64 of [A-Za-z0-9._-] \
                     starting with no '-'"
                ));
            }
            check_path(&format!("holders.{holder}"), checkout)?;
            if let Some(other) = seen.insert(checkout.as_path(), holder) {
                return Err(format!(
                    "binds {} to both {other:?} and {holder:?}; each holder needs its own worktree",
                    checkout.display()
                ));
            }
        }
        for (holder, assignment) in &self.notices {
            if !self.holders.contains_key(holder) {
                return Err(format!(
                    "has a notice assignment for {holder:?}, which is not a holder"
                ));
            }
            check_assignment(&format!("notices.{holder}"), assignment)?;
        }
        if let Some(holder) = self.holders.keys().find(|h| !self.notices.contains_key(*h)) {
            return Err(format!(
                "has no notice assignment for the holder {holder:?}"
            ));
        }
        operator_job::validate(self)
    }
}

/// Checks the notice destination at `key` (`notices.<holder>` or `operators.<name>`): a session
/// and a card, each a plain word.
pub(super) fn check_assignment(key: &str, assignment: &Assignment) -> Result<(), String> {
    if !valid_holder(&assignment.session) {
        return Err(format!(
            "has `{key}.session` {:?}, which is not 1 to 64 of [A-Za-z0-9._-] starting with no \
             '-'",
            assignment.session
        ));
    }
    if !valid_key(&assignment.card) || assignment.card.starts_with('-') {
        return Err(format!(
            "has `{key}.card` {:?}, which is not 1 to 128 of [A-Za-z0-9._-] starting with no '-'",
            assignment.card
        ));
    }
    Ok(())
}

/// The folder names of a Cargo or rustup home, which no configured path may pass through.
const TOOL_HOMES: [&str; 2] = [".cargo", ".rustup"];

/// Whether `part` is `name` in any ASCII letter case, as a case-insensitive volume would open it.
fn is_name(part: &std::ffi::OsStr, name: &str) -> bool {
    part.to_str().is_some_and(|p| p.eq_ignore_ascii_case(name))
}

/// The Cargo or rustup home folder name `path` passes through, if any, in any ASCII letter case.
pub fn tool_home_in(path: &Path) -> Option<&'static str> {
    path.components()
        .find_map(|c| TOOL_HOMES.into_iter().find(|h| is_name(c.as_os_str(), h)))
}

/// As [`tool_home_in`], except that a path inside one installed toolchain,
/// `.rustup/toolchains/<name>` or below it, passes: that compiler distribution is a read-only
/// tool input. Every other part of a rustup home (its proxies, settings, downloads) and every
/// Cargo home is still refused.
pub fn personal_tool_state_in(path: &Path) -> Option<&'static str> {
    let parts: Vec<_> = path.components().map(|c| c.as_os_str()).collect();
    for (i, part) in parts.iter().enumerate() {
        if is_name(part, ".cargo") {
            return Some(".cargo");
        }
        if is_name(part, ".rustup") {
            let in_toolchain = parts.get(i + 1).is_some_and(|p| is_name(p, "toolchains"))
                && parts.get(i + 2).is_some_and(|name| !name.is_empty());
            if !in_toolchain {
                return Some(".rustup");
            }
            // Inside one toolchain: a later home folder name still counts.
            return parts[i + 3..]
                .iter()
                .find_map(|p| TOOL_HOMES.into_iter().find(|h| is_name(p, h)));
        }
    }
    None
}

/// A path value is non-empty, absolute, has no `..` part and lies in no Cargo or rustup home.
pub(super) fn check_path(key: &str, path: &Path) -> Result<(), String> {
    check_path_with(key, path, tool_home_in)
}

/// As [`check_path`], but a path inside one installed toolchain passes
/// ([`personal_tool_state_in`]).
pub(super) fn check_tool_path(key: &str, path: &Path) -> Result<(), String> {
    check_path_with(key, path, personal_tool_state_in)
}

pub(super) fn check_path_with(
    key: &str,
    path: &Path,
    home_in: fn(&Path) -> Option<&'static str>,
) -> Result<(), String> {
    if path.as_os_str().is_empty() {
        return Err(format!("has an empty `{key}`"));
    }
    if !path.is_absolute() {
        return Err(format!(
            "has `{key}` {:?}, which is not an absolute path",
            path.display()
        ));
    }
    if path.components().any(|c| c == Component::ParentDir) {
        return Err(format!(
            "has `{key}` {:?}, which contains `..`",
            path.display()
        ));
    }
    if let Some(home) = home_in(path) {
        return Err(format!(
            "has `{key}` {:?}, which lies in a {home} folder; neither the service nor its jobs \
             use a Cargo or rustup home",
            path.display()
        ));
    }
    Ok(())
}

/// A SHA-256 digest as the config writes it: exactly 64 of `[0-9a-f]`.
pub fn valid_sha256(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

pub(super) fn valid_job_name(name: &str) -> bool {
    !name.is_empty()
        && !name.starts_with('-')
        && name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    pub(crate) const GOOD: &str = r#"
disk = "/Volumes/HyllaBuild"
floor_gib = 25
gate_marker = "/Volumes/HyllaGate/gate-e2e-running"
state_dir = "/Volumes/HyllaBuild/heavy-queue"
path = "/opt/homebrew/opt/python@3.14/libexec/bin:/usr/bin:/bin"
cargo = "/opt/cargo/bin/cargo"
node_bin = "/opt/node/bin"
ci_jobs = ["lint", "frontend-static"]

[holders]
ada = "/repo/lanes/wt-ada"
bo = "/repo/lanes/wt-bo"

[notices.ada]
session = "ada-session"
card = "lane-ada"

[notices.bo]
session = "bo-session"
card = "lane-bo"
"#;

    #[test]
    fn a_cargo_or_path_in_a_cargo_home_is_refused_sealed_and_taken_under_operator() {
        let cargo = with(
            r#"cargo = "/opt/cargo/bin/cargo""#,
            r#"cargo = "/Users/u/.cargo/bin/cargo""#,
        );
        let err = Config::parse(&cargo).unwrap_err();
        assert!(err.contains("lies in a .cargo folder"), "{err}");
        let path = with(":/usr/bin:/bin", ":/Users/u/.cargo/bin:/usr/bin:/bin");
        let err = Config::parse(&path).unwrap_err();
        assert!(err.contains("lies in a .cargo folder"), "{err}");
        for text in [cargo, path] {
            let operator = format!("run_env = \"operator\"\n{text}");
            let config = Config::parse(&operator).unwrap();
            assert_eq!(config.run_env, RunEnv::Operator);
        }
        let relative = with(r#"cargo = "/opt/cargo/bin/cargo""#, r#"cargo = "cargo""#);
        let err = Config::parse(&format!("run_env = \"operator\"\n{relative}")).unwrap_err();
        assert!(err.contains("not an absolute path"), "{err}");
    }

    #[test]
    fn the_gate_marker_limit_is_the_largest_of_the_jobs_that_write_it_or_the_default() {
        let config = Config::parse(GOOD).unwrap();
        assert_eq!(
            config.gate_marker_limit_secs(),
            DEFAULT_GATE_MARKER_LIMIT_SECS
        );
        let job = |name: &str, marker: &str, extra: &str| {
            format!(
                "[operator_jobs.{name}]\ncwd = \"/repo/main\"\nargv = [\"/bin/{name}\"]\n\
                 requesters = [\"orch\"]\nmarker = \"{marker}\"\n{extra}\n"
            )
        };
        let gate = "/Volumes/HyllaGate/gate-e2e-running";
        let text = format!(
            "run_env = \"operator\"\n{GOOD}\n[operators.orch]\nsession = \"orch-session\"\n\
             card = \"orch-card\"\n\n{}{}{}",
            job("beside", gate, "max_secs = 10800\nbeside = true"),
            job("strict", gate, "max_secs = 3600"),
            job("other", "/Volumes/HyllaGate/other", "max_secs = 86400"),
        );
        let config = Config::parse(&text).unwrap();
        assert_eq!(config.gate_marker_limit_secs(), 10800 + 3600);
        let held = text.replacen(
            "max_secs = 3600",
            "max_secs = 3600\nheld_limit_secs = 86400",
            1,
        );
        let config = Config::parse(&held).unwrap();
        assert_eq!(
            config.gate_marker_limit_secs(),
            3600 + 86400,
            "a job's held_limit_secs counts, and the largest sum wins"
        );
    }

    #[test]
    fn the_admission_limits_default_and_are_checked() {
        let config = Config::parse(GOOD).unwrap();
        assert_eq!(config.max_runs, DEFAULT_MAX_RUNS);
        assert_eq!(config.max_load_1m, DEFAULT_MAX_LOAD_1M);
        assert_eq!(config.run_env, RunEnv::Sealed);
        let set = Config::parse(&format!("max_runs = 6\nmax_load_1m = 60\n{GOOD}")).unwrap();
        assert_eq!((set.max_runs, set.max_load_1m), (6, 60));
        for bad in ["max_runs = 0", "max_runs = 17", "max_load_1m = 0"] {
            let err = Config::parse(&format!("{bad}\n{GOOD}")).unwrap_err();
            assert!(err.contains(bad.split(' ').next().unwrap()), "{bad}: {err}");
        }
        let err = Config::parse(&format!("run_env = \"open\"\n{GOOD}")).unwrap_err();
        assert!(err.contains("run_env"), "{err}");
    }

    #[test]
    fn durability_is_full_when_absent_and_takes_only_its_two_words() {
        assert_eq!(Config::parse(GOOD).unwrap().durability, Durability::Full);
        assert_eq!(Durability::default(), Durability::Full);
        for durability in [Durability::Full, Durability::TestsSkip] {
            let text = format!("durability = \"{}\"\n{GOOD}", durability.word());
            assert_eq!(Config::parse(&text).unwrap().durability, durability);
        }
        for bad in ["\"none\"", "\"tests_skip\"", "false"] {
            let err = Config::parse(&format!("durability = {bad}\n{GOOD}")).unwrap_err();
            assert!(err.contains("durability"), "{bad}: {err}");
        }
    }

    #[test]
    fn max_run_secs_is_off_when_absent_and_refused_outside_60_to_86400() {
        assert_eq!(Config::parse(GOOD).unwrap().max_run_secs, None);
        for secs in [MAX_RUN_SECS_MIN, 3600, MAX_RUN_SECS_MAX] {
            let set = Config::parse(&format!("max_run_secs = {secs}\n{GOOD}")).unwrap();
            assert_eq!(set.max_run_secs, Some(secs));
        }
        for secs in [0, MAX_RUN_SECS_MIN - 1, MAX_RUN_SECS_MAX + 1] {
            let err = Config::parse(&format!("max_run_secs = {secs}\n{GOOD}")).unwrap_err();
            assert!(
                err.contains("`max_run_secs`") && err.contains("60 to 86400"),
                "{secs}: {err}"
            );
        }
    }

    #[test]
    fn waiting_limit_secs_defaults_to_3600_and_is_refused_outside_60_to_86400() {
        let config = Config::parse(GOOD).unwrap();
        assert_eq!(config.waiting_limit_secs, DEFAULT_WAITING_LIMIT_SECS);
        assert_eq!(DEFAULT_WAITING_LIMIT_SECS, 3600);
        for secs in [WAITING_LIMIT_SECS_MIN, 600, WAITING_LIMIT_SECS_MAX] {
            let set = Config::parse(&format!("waiting_limit_secs = {secs}\n{GOOD}")).unwrap();
            assert_eq!(set.waiting_limit_secs, secs);
        }
        for secs in [0, WAITING_LIMIT_SECS_MIN - 1, WAITING_LIMIT_SECS_MAX + 1] {
            let err = Config::parse(&format!("waiting_limit_secs = {secs}\n{GOOD}")).unwrap_err();
            assert_eq!(
                err,
                format!(
                    "has `waiting_limit_secs` {secs}, which is not a whole number from 60 to \
                     86400; leave it out for 3600"
                ),
            );
        }
        for bad in ["-1", "\"3600\"", "3600.0"] {
            let err = Config::parse(&format!("waiting_limit_secs = {bad}\n{GOOD}")).unwrap_err();
            assert!(err.contains("cannot be parsed"), "{bad}: {err}");
        }
    }

    #[test]
    fn open_files_defaults_to_65536_and_is_refused_outside_its_bounds() {
        assert_eq!(Config::parse(GOOD).unwrap().open_files, DEFAULT_OPEN_FILES);
        assert_eq!(DEFAULT_OPEN_FILES, 65_536);
        for n in [OPEN_FILES_MIN, 10_240, DEFAULT_OPEN_FILES, OPEN_FILES_MAX] {
            let set = Config::parse(&format!("open_files = {n}\n{GOOD}")).unwrap();
            assert_eq!(set.open_files, n);
        }
        for n in [0, OPEN_FILES_MIN - 1, OPEN_FILES_MAX + 1] {
            let err = Config::parse(&format!("open_files = {n}\n{GOOD}")).unwrap_err();
            assert!(
                err.contains(&format!("has `open_files` {n}"))
                    && err.contains("from 1024 to 1048576")
                    && err.contains("leave it out for 65536"),
                "{n}: {err}"
            );
        }
        for bad in ["-1", "\"65536\"", "65536.0"] {
            let err = Config::parse(&format!("open_files = {bad}\n{GOOD}")).unwrap_err();
            assert!(err.contains("cannot be parsed"), "{bad}: {err}");
        }
    }

    fn with(from: &str, to: &str) -> String {
        assert!(GOOD.contains(from), "fixture lacks {from:?}");
        GOOD.replacen(from, to, 1)
    }

    #[test]
    fn a_complete_config_parses_to_its_values() {
        let config = Config::parse(GOOD).unwrap();
        assert_eq!(config.disk, PathBuf::from("/Volumes/HyllaBuild"));
        assert_eq!(config.floor_gib, 25);
        assert_eq!(config.ci_jobs, ["lint", "frontend-static"]);
        assert_eq!(config.holders["ada"], PathBuf::from("/repo/lanes/wt-ada"));
        assert_eq!(
            config.notices["ada"],
            Assignment {
                session: "ada-session".into(),
                card: "lane-ada".into(),
            }
        );
    }

    #[test]
    fn the_notices_table_is_required() {
        let without = GOOD.split("\n[notices.ada]").next().unwrap();
        let err = Config::parse(without).unwrap_err();
        assert!(err.contains("notices"), "{err}");
    }

    #[test]
    fn an_assignment_needs_both_keys_and_no_other() {
        let err = Config::parse(&with("card = \"lane-ada\"\n", "")).unwrap_err();
        assert!(err.contains("missing field `card`"), "{err}");
        let err = Config::parse(&with(
            "card = \"lane-ada\"\n",
            "card = \"lane-ada\"\nto = \"orch\"\n",
        ))
        .unwrap_err();
        assert!(err.contains("unknown field `to`"), "{err}");
    }

    #[test]
    fn an_assignment_for_a_name_that_is_not_a_holder_is_refused() {
        let text = format!("{GOOD}\n[notices.cy]\nsession = \"cy\"\ncard = \"lane-cy\"\n");
        let err = Config::parse(&text).unwrap_err();
        assert!(err.contains("not a holder"), "{err}");
    }

    #[test]
    fn a_holder_without_an_assignment_is_refused() {
        let text = GOOD.split("\n[notices.bo]").next().unwrap();
        let err = Config::parse(text).unwrap_err();
        assert!(
            err.contains("no notice assignment for the holder \"bo\""),
            "{err}"
        );
    }

    #[test]
    fn a_session_or_card_outside_its_charset_is_refused() {
        let long_session = format!("session = \"{}\"", "s".repeat(65));
        let long_card = format!("card = \"{}\"", "c".repeat(129));
        for (from, to, field) in [
            (
                "session = \"ada-session\"",
                long_session.as_str(),
                "session",
            ),
            ("card = \"lane-ada\"", long_card.as_str(), "card"),
            ("session = \"ada-session\"", "session = \"a da\"", "session"),
            ("session = \"ada-session\"", "session = \"-ada\"", "session"),
            ("session = \"ada-session\"", "session = \"\"", "session"),
            ("card = \"lane-ada\"", "card = \"lane/ada\"", "card"),
            ("card = \"lane-ada\"", "card = \"-lane\"", "card"),
            ("card = \"lane-ada\"", "card = \"\"", "card"),
        ] {
            let err = Config::parse(&with(from, to)).unwrap_err();
            assert!(err.contains(&format!("notices.ada.{field}")), "{to}: {err}");
        }
    }

    #[test]
    fn fixture_rustc_is_optional_and_parses_to_its_path() {
        assert_eq!(Config::parse(GOOD).unwrap().fixture_rustc, None);
        let text = format!("fixture_rustc = \"/opt/tc/bin/rustc\"\n{GOOD}");
        assert_eq!(
            Config::parse(&text).unwrap().fixture_rustc,
            Some(PathBuf::from("/opt/tc/bin/rustc"))
        );
    }

    #[test]
    fn a_relative_empty_or_nul_fixture_rustc_is_refused() {
        // The NUL comes in as a TOML escape, so the parse itself yields it.
        for (value, says) in [
            (r#""bin/rustc""#, "not an absolute path"),
            (r#""rustc""#, "not an absolute path"),
            (r#""""#, "empty"),
            (r#""/opt/tc/bin/rust\u0000c""#, "NUL"),
        ] {
            let text = format!("fixture_rustc = {value}\n{GOOD}");
            let err = Config::parse(&text).unwrap_err();
            assert!(
                err.contains("fixture_rustc") && err.contains(says),
                "{value}: {err}"
            );
        }
    }

    #[test]
    fn the_reviewed_digests_are_optional_and_parse_to_their_text() {
        let config = Config::parse(GOOD).unwrap();
        assert_eq!(config.fixture_rustc_sha256, None);
        assert_eq!(config.fixture_cargo_sha256, None);
        let rustc = "0123456789abcdef".repeat(4);
        let cargo = "f".repeat(64);
        let text = format!(
            "fixture_rustc_sha256 = \"{rustc}\"\nfixture_cargo_sha256 = \"{cargo}\"\n{GOOD}"
        );
        let config = Config::parse(&text).unwrap();
        assert_eq!(config.fixture_rustc_sha256.as_deref(), Some(rustc.as_str()));
        assert_eq!(config.fixture_cargo_sha256.as_deref(), Some(cargo.as_str()));
    }

    #[test]
    fn a_malformed_reviewed_digest_is_refused_naming_its_key() {
        let upper = "A".repeat(64);
        let short = "a".repeat(63);
        let long = "a".repeat(65);
        let not_hex = format!("{}g", "a".repeat(63));
        let prefixed = format!("0x{}", "a".repeat(62));
        let spaced = format!(" {}", "a".repeat(63));
        let multibyte = format!("{}é", "a".repeat(62));
        for key in ["fixture_rustc_sha256", "fixture_cargo_sha256"] {
            for value in [
                "", &upper, &short, &long, &not_hex, &prefixed, &spaced, &multibyte,
            ] {
                let text = format!("{key} = \"{value}\"\n{GOOD}");
                let err = Config::parse(&text).unwrap_err();
                assert!(
                    err.contains(&format!("`{key}`")) && err.contains("64 lowercase hex"),
                    "{key} = {value:?}: {err}"
                );
            }
            let text = format!("{key} = 7\n{GOOD}");
            let err = Config::parse(&text).unwrap_err();
            assert!(err.contains("cannot be parsed"), "{key} = 7: {err}");
        }
    }

    #[test]
    fn git_common_dir_is_optional_absolute_and_free_of_parent_parts() {
        assert_eq!(Config::parse(GOOD).unwrap().git_common_dir, None);
        let text = format!("git_common_dir = \"/repo\"\n{GOOD}");
        assert_eq!(
            Config::parse(&text).unwrap().git_common_dir,
            Some(PathBuf::from("/repo"))
        );
        for (value, says) in [
            ("repo", "not an absolute path"),
            ("/repo/../other", "contains `..`"),
            ("", "empty"),
        ] {
            let text = format!("git_common_dir = \"{value}\"\n{GOOD}");
            let err = Config::parse(&text).unwrap_err();
            assert!(
                err.contains("git_common_dir") && err.contains(says),
                "{value}: {err}"
            );
        }
    }

    #[test]
    fn an_unknown_top_level_key_is_refused() {
        let text = format!("lock_root = \"/Volumes/HyllaBuild\"\n{GOOD}");
        let err = Config::parse(&text).unwrap_err();
        assert!(err.contains("lock_root"), "{err}");
    }

    #[test]
    fn every_key_is_required() {
        for key in [
            "disk = ",
            "floor_gib = ",
            "gate_marker = ",
            "state_dir = ",
            "path = ",
            "cargo = ",
            "node_bin = ",
            "ci_jobs = ",
        ] {
            let text: String = GOOD
                .lines()
                .filter(|line| !line.starts_with(key))
                .map(|line| format!("{line}\n"))
                .collect();
            let missing = key.trim_end_matches(" = ");
            let err = Config::parse(&text).unwrap_err();
            assert!(err.contains(missing), "{missing}: {err}");
        }
        let without_holders = GOOD.split("[holders]").next().unwrap();
        let err = Config::parse(without_holders).unwrap_err();
        assert!(err.contains("holders"), "{err}");
    }

    #[test]
    fn a_relative_path_is_refused() {
        for (from, to) in [
            (
                r#"disk = "/Volumes/HyllaBuild""#,
                r#"disk = "Volumes/HyllaBuild""#,
            ),
            (r#"cargo = "/opt/cargo/bin/cargo""#, r#"cargo = "cargo""#),
            (
                r#"node_bin = "/opt/node/bin""#,
                r#"node_bin = "node_modules/.bin""#,
            ),
            (r#"ada = "/repo/lanes/wt-ada""#, r#"ada = "lanes/wt-ada""#),
            (":/usr/bin:", ":usr/bin:"),
        ] {
            let err = Config::parse(&with(from, to)).unwrap_err();
            assert!(err.contains("not an absolute path"), "{to}: {err}");
        }
    }

    #[test]
    fn a_parent_dir_part_is_refused() {
        let err = Config::parse(&with(
            r#"state_dir = "/Volumes/HyllaBuild/heavy-queue""#,
            r#"state_dir = "/Volumes/HyllaBuild/../heavy-queue""#,
        ))
        .unwrap_err();
        assert!(err.contains(".."), "{err}");
    }

    #[test]
    fn an_empty_path_list_is_refused() {
        let err = Config::parse(&with(
            r#"path = "/opt/homebrew/opt/python@3.14/libexec/bin:/usr/bin:/bin""#,
            r#"path = """#,
        ))
        .unwrap_err();
        assert!(err.contains("empty"), "{err}");
    }

    #[test]
    fn a_wrongly_typed_value_is_refused() {
        let err = Config::parse(&with("floor_gib = 25", r#"floor_gib = "25""#)).unwrap_err();
        assert!(err.contains("cannot be parsed"), "{err}");
    }

    #[test]
    fn a_ci_job_that_reaches_every_job_or_needs_a_scratch_root_is_refused() {
        for job in EXCLUDED_CI_JOBS {
            let err = Config::parse(&with(r#""lint", "#, &format!("\"{job}\", "))).unwrap_err();
            assert!(err.contains("never runs"), "{job}: {err}");
        }
    }

    #[test]
    fn a_holder_name_outside_the_charset_is_refused() {
        for name in [r#""a da""#, r#"".""#, r#""..""#] {
            let err = Config::parse(&with("ada = ", &format!("{name} = "))).unwrap_err();
            assert!(err.contains("not 1 to 64"), "{name}: {err}");
        }
    }

    #[test]
    fn a_holder_name_starting_with_a_dash_is_refused() {
        for name in [r#""-ada""#, r#""--locked""#] {
            let err = Config::parse(&with("ada = ", &format!("{name} = "))).unwrap_err();
            assert!(err.contains("starting with no '-'"), "{name}: {err}");
        }
    }

    #[test]
    fn a_ci_job_name_outside_its_charset_is_refused() {
        for job in ["Lint", "-x", ""] {
            let err = Config::parse(&with(r#""lint", "#, &format!("\"{job}\", "))).unwrap_err();
            assert!(err.contains("not a job name"), "{job:?}: {err}");
        }
    }

    #[test]
    fn a_path_without_python_first_is_refused() {
        let err = Config::parse(&with(
            r#"path = "/opt/homebrew/opt/python@3.14/libexec/bin:/usr/bin:/bin""#,
            r#"path = "/usr/bin:/opt/homebrew/opt/python@3.14/libexec/bin:/bin""#,
        ))
        .unwrap_err();
        assert!(err.contains("python@3.14"), "{err}");
    }

    #[test]
    fn a_path_in_a_cargo_or_rustup_home_is_refused_naming_its_key() {
        for (from, to, key) in [
            (
                r#"cargo = "/opt/cargo/bin/cargo""#,
                r#"cargo = "/Users/u/.cargo/bin/cargo""#,
                "cargo",
            ),
            (
                r#"node_bin = "/opt/node/bin""#,
                r#"node_bin = "/Users/u/.rustup/bin""#,
                "node_bin",
            ),
            (
                "path = \"/opt/homebrew/opt/python@3.14/libexec/bin:/usr/bin:/bin\"",
                "path = \"/opt/homebrew/opt/python@3.14/libexec/bin:/Users/u/.cargo/bin:/bin\"",
                "path",
            ),
        ] {
            let err = Config::parse(&with(from, to)).unwrap_err();
            assert!(err.contains(&format!("`{key}`")), "{to}: {err}");
            assert!(err.contains("Cargo or rustup home"), "{to}: {err}");
        }
        // A proxy or any other part of a Cargo or rustup home is refused for the fixture rustc.
        for rustc in [
            "/Users/u/.cargo/bin/rustc",
            "/Users/u/.rustup/bin/rustc",
            "/Users/u/.rustup/toolchains",
            "/Users/u/.rustup/settings.toml",
            "/Users/u/.rustup/toolchains/1.99.0-aarch64-apple-darwin/.cargo/bin/rustc",
            // A case-insensitive volume opens these as the homes themselves.
            "/Users/u/.Cargo/bin/rustc",
            "/Users/u/.RUSTUP/bin/rustc",
        ] {
            let text = format!("fixture_rustc = \"{rustc}\"\n{GOOD}");
            let err = Config::parse(&text).unwrap_err();
            assert!(err.contains("`fixture_rustc`"), "{rustc}: {err}");
        }
        // One installed toolchain is a read-only tool input, for the fixture rustc only.
        let rustc = "/Users/u/.rustup/toolchains/1.99.0-aarch64-apple-darwin/bin/rustc";
        let text = format!("fixture_rustc = \"{rustc}\"\n{GOOD}");
        let config = Config::parse(&text).unwrap();
        assert_eq!(config.fixture_rustc.as_deref(), Some(Path::new(rustc)));
        // So is one named in another ASCII case, as a case-insensitive volume opens it.
        let rustc = "/Users/u/.rustup/TOOLCHAINS/1.99.0-aarch64-apple-darwin/bin/rustc";
        let text = format!("fixture_rustc = \"{rustc}\"\n{GOOD}");
        assert!(Config::parse(&text).is_ok(), "{rustc}");
        let text = with(
            r#"cargo = "/opt/cargo/bin/cargo""#,
            r#"cargo = "/Users/u/.rustup/toolchains/1.99.0-aarch64-apple-darwin/bin/cargo""#,
        );
        assert!(
            Config::parse(&text).is_err(),
            "only the fixture rustc may lie in a toolchain"
        );
        // A folder only named like one is no Cargo home.
        let text = with(
            r#"cargo = "/opt/cargo/bin/cargo""#,
            r#"cargo = "/opt/x.cargo/cargo""#,
        );
        assert!(Config::parse(&text).is_ok());
    }

    #[test]
    fn two_holders_bound_to_one_worktree_are_refused() {
        let err = Config::parse(&with(
            r#"bo = "/repo/lanes/wt-bo""#,
            r#"bo = "/repo/lanes/wt-ada""#,
        ))
        .unwrap_err();
        assert!(err.contains("both"), "{err}");
    }

    #[test]
    fn two_holders_bound_to_spellings_of_one_worktree_are_refused() {
        for spelling in [
            "/repo/lanes/./wt-ada",
            "/repo/lanes/wt-ada/",
            "/repo//lanes/wt-ada",
            "/repo/lanes/wt-ada/.",
        ] {
            let err = Config::parse(&with(
                r#"bo = "/repo/lanes/wt-bo""#,
                &format!("bo = {spelling:?}"),
            ))
            .unwrap_err();
            assert!(err.contains("both \"ada\" and \"bo\""), "{spelling}: {err}");
        }
        // A different folder is no duplicate.
        assert!(
            Config::parse(&with(
                r#"bo = "/repo/lanes/wt-bo""#,
                r#"bo = "/repo/lanes/wt-ada2""#,
            ))
            .is_ok()
        );
    }
}
