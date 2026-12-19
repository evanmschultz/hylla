//! The typed, exact parse of the main checkout's untracked `.hylla/heavy-queue.toml`.
//!
//! Every key but the three `fixture_*` keys, `git_common_dir`, the admission limits (with the
//! weight cap and the memory holds),
//! `max_run_secs`, `waiting_limit_secs`, `run_warn_secs`, `leftover_warn_secs`,
//! `leftover_stop_secs`, `operator_warn_secs`, `open_files`, `run_env` and the operator tables
//! (`[operators]` and `[operator_jobs]`, see [`super::operator_job`]) is required and no other
//! key is allowed. No lane is named here: a lane is known by its own worktree folder (see
//! `super::facts`), and its notices go on `lane_notice_card`, to the lane's recorded owner or,
//! with none, to the operators ([`Config::lane_assignments`]). A config that still holds the
//! `[holders]` or `[notices.*]` tables is refused with one sentence that says to delete them.
//! Every path is absolute with no `..` part: a relative path would mean a different place to each
//! reader, so it is refused, never resolved. No path lies in a `.cargo`
//! or `.rustup` folder: those are a Cargo or rustup home, most often the operator's, whose
//! binaries, proxies and config neither the service nor its jobs may use. Two exceptions hold.
//! `fixture_rustc` may name a binary inside one installed toolchain,
//! `.rustup/toolchains/<name>/`: that compiler distribution is a read-only tool input, not
//! personal state, and only its exact configured path is used. Under `run_env = "operator"` the
//! `cargo` program and the `PATH` folders may lie in a Cargo or rustup home, since such a run
//! uses the operator's own.

use std::collections::{BTreeMap, BTreeSet};
use std::path::{Component, Path, PathBuf};

use serde::Deserialize;

use super::operator_job::{self, OperatorJob};
use super::request::{valid_holder, valid_key};
use super::weight;

/// The config file, relative to the main checkout.
pub const CONFIG_FILE: &str = ".hylla/heavy-queue.toml";

/// ci-job names the config may never list: every run that holds the gate's checkout
/// (`checkout_holder` in `xtask/src/ci_job.rs`, whose tests keep the two in step). `all`,
/// `changed`, `release-check` and `nightly` reach many jobs; the rest start and close test apps
/// under fixed ids, seed big boards or need a scratch root the service does not give, so a lane's
/// run of one would meet a gate round.
pub const EXCLUDED_CI_JOBS: [&str; 10] = [
    "all",
    "changed",
    "release-check",
    "nightly",
    "real-app",
    "timing",
    "e2e",
    "e2e-full",
    "tauri-suites",
    "docs",
];

#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    /// The build volume the lock root lies on, and, when `build_volumes` is absent, the one
    /// build volume every admitted build folder lies under.
    pub disk: PathBuf,
    /// Free space below which nothing is admitted, the same floor on each volume: judged on
    /// `disk`, which holds every run's output, and on the build volume a run's own build folder
    /// lies on. `disk` under it holds every run; another volume under it holds only the lanes
    /// that build on it.
    pub floor_gib: u64,
    /// Every build volume a lane's own build folder may lie on, read through
    /// [`Config::build_volumes`], `disk` among them, each judged by the same floor. Absent means
    /// `disk` alone. A lane's own build folder is
    /// `hylla-build-<worktree folder name>` on one of them; the service's own state stays where
    /// `state_dir` and the lock root put it. A binary older than this key refuses a config that
    /// names it, as an unknown field: add the key only after the binary swap.
    #[serde(default)]
    pub build_volumes: Option<Vec<PathBuf>>,
    /// The gate's end-to-end marker file; no run starts while it exists.
    pub gate_marker: PathBuf,
    /// The service's own folder: socket, run store and audit log.
    pub state_dir: PathBuf,
    /// The child's whole `PATH`, a list of absolute folders.
    pub path: String,
    /// The cargo program every cargo run starts.
    pub cargo: PathBuf,
    /// A Node folder the config must still name. No run starts a program from it: `playwright`,
    /// `knip` and `vitest` start the checkout's own `node_modules/.bin` programs.
    pub node_bin: PathBuf,
    /// The ci-job names a request may run.
    pub ci_jobs: Vec<String>,
    /// The board card every lane's run notices are written on. A request never names one, so a
    /// submit cannot send a notice anywhere else.
    pub lane_notice_card: String,
    /// The pinned 1.100.1 rustc the fixture runner builds with. Optional, since only a fixture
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
    /// The most weight the live runs may hold together, the new run's own weight counted
    /// ([`super::weight`]): [`weight::MAX_WEIGHT_MIN`] to [`weight::MAX_WEIGHT_MAX`],
    /// [`weight::DEFAULT_MAX_WEIGHT`] when absent. A binary older than this key refuses a config
    /// that names it, as an unknown field: add the key only after the binary swap.
    #[serde(default = "default_max_weight")]
    pub max_weight: u32,
    /// Which memory pressure holds admission: `"warn"` or `"critical"`, [`HoldPressure::Warn`]
    /// when absent. Critical always holds; warn holds only while a run of this service is live,
    /// never for a lock it did not take alone. Added only after the binary swap, as `max_weight`
    /// is.
    #[serde(default)]
    pub hold_pressure: HoldPressure,
    /// How full swap may be, in percent of its total, before pressure warn holds under
    /// `hold_pressure = "critical"` while a run of this service is live; under `"warn"` it is
    /// never read, since warn holds by itself. 1 to 100, [`DEFAULT_MAX_SWAP_PCT`] when absent;
    /// `100` turns the swap hold off. A swap total of 0 never holds. Added only after the binary
    /// swap, as `max_weight` is.
    #[serde(default = "default_max_swap_pct")]
    pub max_swap_pct: u32,
    /// The most runs admitted at once while an operator job declared `beside` is live, counted
    /// as `max_runs` counts them: 1 to `max_runs`. Read it through
    /// [`Config::max_runs_beside_job`]: absent means [`DEFAULT_MAX_RUNS_BESIDE_JOB`], or
    /// `max_runs` when that is lower. Runs beside a gate round slow it and time its tests out, so
    /// a round gets most of the machine. Only new admissions wait; a run already live goes on.
    #[serde(default)]
    pub max_runs_beside_job: Option<u32>,
    /// How long an ordinary run may run, in seconds: [`MAX_RUN_SECS_MIN`] to
    /// [`MAX_RUN_SECS_MAX`]. Absent means no limit. At the limit the run's owner sends the run's
    /// group its one SIGTERM, and one SIGKILL after the grace if the run is still the service's
    /// unreaped child (`super::command_runner`).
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
    /// How long an ordinary run may run before the service warns its lane's owner and every
    /// operator, in seconds: [`WARN_SECS_MIN`] to [`WARN_SECS_MAX`], [`DEFAULT_RUN_WARN_SECS`]
    /// when absent. A warning stops nothing: it is one console line, one audit line and one
    /// notice, once per run, and the run's lane sees it before each command's output. The four
    /// warning keys have defaults, so with them no config change is needed at all. A binary
    /// older than these keys
    /// refuses a config that names one, as an unknown field: add a key only after the binary
    /// swap.
    #[serde(default = "default_run_warn_secs")]
    pub run_warn_secs: u64,
    /// How long, after a `playwright`, `knip` or `vitest` run's main program ended, processes of
    /// the run may still keep its slot before the service warns as `run_warn_secs` does, in
    /// seconds: [`WARN_SECS_MIN`] to [`WARN_SECS_MAX`], [`DEFAULT_LEFTOVER_WARN_SECS`] when
    /// absent. Added only after the binary swap, as `run_warn_secs` is.
    #[serde(default = "default_leftover_warn_secs")]
    pub leftover_warn_secs: u64,
    /// How long, after such a run's main program ended, processes of the run may still keep its
    /// slot before the service stops the run as its lane's `heavy stop` does: each tracked
    /// process gets one SIGTERM, and one SIGKILL after the grace. A process the token alone
    /// found is never signalled by it, and an operator job never. [`WARN_SECS_MIN`] to
    /// [`WARN_SECS_MAX`], [`DEFAULT_LEFTOVER_STOP_SECS`] when absent; `0` turns the stop off,
    /// and the leftover warning still comes. `None` here is off. Added only after the binary
    /// swap, as `run_warn_secs` is.
    #[serde(
        default = "default_leftover_stop_secs",
        deserialize_with = "off_or_secs"
    )]
    pub leftover_stop_secs: Option<u64>,
    /// How long an operator job (the gate's round) may run before the service warns its
    /// operator and every other operator, in seconds: [`WARN_SECS_MIN`] to [`WARN_SECS_MAX`],
    /// [`DEFAULT_OPERATOR_WARN_SECS`] when absent. Its own number, since a gate round runs
    /// longer than any lane's run. Warn only: one console line, one audit line and one notice,
    /// once per job run; no limit of this service stops an operator job for its time. Added
    /// only after the binary swap, as `run_warn_secs` is.
    #[serde(default = "default_operator_warn_secs")]
    pub operator_warn_secs: u64,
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
    /// Each operator's notice destination. An operator is a requester of operator jobs that gets
    /// a secret file and is bound to no worktree; no lane may have an operator's name. Only under
    /// `run_env = "operator"`.
    #[serde(default)]
    pub operators: BTreeMap<String, Assignment>,
    /// The jobs the operator's config declares whole, by name. Only under
    /// `run_env = "operator"`.
    #[serde(default)]
    pub operator_jobs: BTreeMap<String, OperatorJob>,
}

/// The run count a config that names none gets.
pub const DEFAULT_MAX_RUNS: u32 = 4;
/// The run count beside a live beside operator job that a config naming none gets, when its
/// `max_runs` is not lower: the developer's ruling for lane runs beside a gate round.
pub const DEFAULT_MAX_RUNS_BESIDE_JOB: u32 = 2;
/// How long the gate marker holds ordinary admission when no operator job declares it as its
/// marker: a gate round of up to three hours, plus the default held limit of one hour.
pub const DEFAULT_GATE_MARKER_LIMIT_SECS: u64 = 4 * 3600;
/// The load limit a config that names none gets: this Mac's 1-minute load sits near 37 with the
/// gate and one app build running, so a lower limit would admit nothing.
pub const DEFAULT_MAX_LOAD_1M: u32 = 48;
/// The swap share a config that names none holds at: swap nearly full while memory pressure is up.
pub const DEFAULT_MAX_SWAP_PCT: u32 = 90;

/// The shortest `max_run_secs` a config may set: a shorter limit would stop an honest build.
pub const MAX_RUN_SECS_MIN: u64 = 60;
/// The longest `max_run_secs` a config may set: one day.
pub const MAX_RUN_SECS_MAX: u64 = 86_400;

/// The waiting limit a config that names none gets: one hour, heavy-run's own wait limit for
/// the same kind of lock.
pub const DEFAULT_WAITING_LIMIT_SECS: u64 = crate::heavy_run::STUCK_LIMIT.as_secs();
/// The shortest `waiting_limit_secs` a config may set: a shorter one counts a run whose group is
/// still ending as lost.
pub const WAITING_LIMIT_SECS_MIN: u64 = 60;
/// The longest `waiting_limit_secs` a config may set: one day.
pub const WAITING_LIMIT_SECS_MAX: u64 = 86_400;

/// The run warning a config that names none gets: 35 minutes. A lane's longest run takes
/// about 30 minutes, so a run past this one likely has something wrong.
pub const DEFAULT_RUN_WARN_SECS: u64 = 2_100;
/// The leftover warning a config that names none gets: five minutes, thirty times the group
/// bound a cargo run's leftovers get.
pub const DEFAULT_LEFTOVER_WARN_SECS: u64 = 300;
/// The leftover stop a config that names none gets: five minutes, the leftover warning's own
/// time, so leftovers are warned and stopped together.
pub const DEFAULT_LEFTOVER_STOP_SECS: u64 = 300;
/// The operator job warning a config that names none gets: 70 minutes. A gate round takes 26
/// to 65 minutes.
pub const DEFAULT_OPERATOR_WARN_SECS: u64 = 4_200;
/// The shortest `run_warn_secs`, `leftover_warn_secs`, `leftover_stop_secs` (but its `0`, which
/// is off) or `operator_warn_secs` a config may set:
/// the group bound, past which a run's leftovers are already named in its output.
pub const WARN_SECS_MIN: u64 = 10;
/// The longest of those a config may set: one day.
pub const WARN_SECS_MAX: u64 = 86_400;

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

fn default_max_weight() -> u32 {
    weight::DEFAULT_MAX_WEIGHT
}

fn default_max_swap_pct() -> u32 {
    DEFAULT_MAX_SWAP_PCT
}

fn default_waiting_limit_secs() -> u64 {
    DEFAULT_WAITING_LIMIT_SECS
}

fn default_run_warn_secs() -> u64 {
    DEFAULT_RUN_WARN_SECS
}

fn default_leftover_warn_secs() -> u64 {
    DEFAULT_LEFTOVER_WARN_SECS
}

fn default_leftover_stop_secs() -> Option<u64> {
    Some(DEFAULT_LEFTOVER_STOP_SECS)
}

fn default_operator_warn_secs() -> u64 {
    DEFAULT_OPERATOR_WARN_SECS
}

/// `leftover_stop_secs` as the config writes it: `0` is off, any other number the seconds,
/// which [`Config::validate`] then bounds.
fn off_or_secs<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Option<u64>, D::Error> {
    let secs = u64::deserialize(d)?;
    Ok((secs != 0).then_some(secs))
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

/// The memory pressure level at or over which admission holds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum HoldPressure {
    /// Warn or critical holds, warn only while a run of this service is live: a busy Mac reads
    /// warn when load is near or over its limit.
    #[default]
    Warn,
    /// Critical holds; warn holds only while a run of this service is live and swap is full.
    Critical,
}

impl HoldPressure {
    /// The word a config writes for it, and the start line shows.
    pub fn word(self) -> &'static str {
        match self {
            HoldPressure::Warn => "warn",
            HoldPressure::Critical => "critical",
        }
    }
}

/// Where a requester's run notices go: the session addressed and the card they are written on.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Assignment {
    pub session: String,
    pub card: String,
}

impl Config {
    /// Parses and checks the text of [`CONFIG_FILE`]. The error says what is wrong.
    pub fn parse(text: &str) -> Result<Self, String> {
        if let Ok(table) = toml::from_str::<toml::Table>(text)
            && (table.contains_key("holders") || table.contains_key("notices"))
        {
            return Err(OLD_LANE_TABLES.into());
        }
        let config: Config = toml::from_str(text)
            .map_err(|e| format!("cannot be parsed ({})", e.to_string().trim_end()))?;
        config.validate()?;
        Ok(config)
    }

    /// Runs [`Config::parse`]'s checks on a config built in code, such as the one
    /// `heavy serve-fixture` makes for its own folders.
    #[cfg(target_os = "macos")]
    pub(super) fn checked(self) -> Result<Self, String> {
        self.validate()?;
        Ok(self)
    }

    /// Every build volume a lane's own build folder may lie on, in the config's order:
    /// `build_volumes` when set, else `disk` alone.
    pub fn build_volumes(&self) -> &[PathBuf] {
        self.build_volumes
            .as_deref()
            .unwrap_or(std::slice::from_ref(&self.disk))
    }

    /// The most runs admitted at once while an operator job declared `beside` is live:
    /// `max_runs_beside_job` when set, else [`DEFAULT_MAX_RUNS_BESIDE_JOB`] or `max_runs`,
    /// whichever is lower, so a config with `max_runs = 1` and no such key still loads.
    pub fn max_runs_beside_job(&self) -> u32 {
        self.max_runs_beside_job
            .unwrap_or(DEFAULT_MAX_RUNS_BESIDE_JOB.min(self.max_runs))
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

    /// Where the notices of `name`'s runs go: an operator's `[operators]` assignment, or for any
    /// other name the session of that name on `lane_notice_card`. A lane's folder name is no
    /// board session, so for a lane this stands only where no better address is known: see
    /// [`Config::lane_assignments`].
    pub fn assignment(&self, name: &str) -> Assignment {
        self.operators
            .get(name)
            .cloned()
            .unwrap_or_else(|| Assignment {
                session: name.to_string(),
                card: self.lane_notice_card.clone(),
            })
    }

    /// Where the notices of a run of the lane in folder `folder` go, each on `lane_notice_card`:
    /// to `owner`, the owner recorded for the folder's branch when the notice is written
    /// ([`super::lane_owner`]); with none, to each operator's session once; with no operator
    /// either, to the session of the folder's name, which no board session has, so such a notice
    /// reaches no one.
    pub fn lane_assignments(&self, folder: &str, owner: Option<String>) -> Vec<Assignment> {
        let mut sessions: Vec<String> = match owner {
            Some(owner) => vec![owner],
            None => self
                .operators
                .values()
                .map(|assignment| assignment.session.clone())
                .collect::<BTreeSet<_>>()
                .into_iter()
                .collect(),
        };
        if sessions.is_empty() {
            sessions.push(folder.to_string());
        }
        sessions
            .into_iter()
            .map(|session| Assignment {
                session,
                card: self.lane_notice_card.clone(),
            })
            .collect()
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
        if let Some(volumes) = &self.build_volumes {
            check_build_volumes(volumes, &self.disk)?;
        }
        if let Some(common) = &self.git_common_dir {
            check_path("git_common_dir", common)?;
        }
        if !(1..=16).contains(&self.max_runs) {
            return Err(format!(
                "has `max_runs` {}, which is not a whole number from 1 to 16",
                self.max_runs
            ));
        }
        if let Some(beside) = self.max_runs_beside_job
            && !(1..=self.max_runs).contains(&beside)
        {
            return Err(format!(
                "has `max_runs_beside_job` {beside}, which is not a whole number from 1 to its \
                 `max_runs` {}",
                self.max_runs
            ));
        }
        if self.max_load_1m == 0 {
            return Err("has `max_load_1m` 0, which admits nothing".into());
        }
        if !(weight::MAX_WEIGHT_MIN..=weight::MAX_WEIGHT_MAX).contains(&self.max_weight) {
            return Err(format!(
                "has `max_weight` {}, which is not a whole number from {} to {}; leave it out \
                 for {}",
                self.max_weight,
                weight::MAX_WEIGHT_MIN,
                weight::MAX_WEIGHT_MAX,
                weight::DEFAULT_MAX_WEIGHT
            ));
        }
        if !(1..=100).contains(&self.max_swap_pct) {
            return Err(format!(
                "has `max_swap_pct` {}, which is not a whole number from 1 to 100; leave it out \
                 for {DEFAULT_MAX_SWAP_PCT}",
                self.max_swap_pct
            ));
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
        for (key, secs) in [
            ("run_warn_secs", Some(self.run_warn_secs)),
            ("leftover_warn_secs", Some(self.leftover_warn_secs)),
            ("leftover_stop_secs", self.leftover_stop_secs),
            ("operator_warn_secs", Some(self.operator_warn_secs)),
        ] {
            if let Some(secs) = secs
                && !(WARN_SECS_MIN..=WARN_SECS_MAX).contains(&secs)
            {
                return Err(format!(
                    "has `{key}` {secs}, which is not a whole number from {WARN_SECS_MIN} to \
                     {WARN_SECS_MAX}"
                ));
            }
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
        for name in &self.ci_jobs {
            if !valid_job_name(name) {
                return Err(format!(
                    "has the ci-job name {name:?}, which is not a job name"
                ));
            }
            if EXCLUDED_CI_JOBS.contains(&name.as_str()) {
                return Err(format!(
                    "lists the ci-job {name:?}, which the queue never runs: it reaches every \
                     job or holds the gate's checkout; take it off `ci_jobs`"
                ));
            }
        }
        check_card("lane_notice_card", &self.lane_notice_card)?;
        operator_job::validate(self)
    }
}

/// Checks `build_volumes`: at least one, each an absolute path as every config path is, none
/// named twice and none inside another, so each lane's own build folder lies on exactly one, no
/// two with the same folder name, which every session's hold names a volume by, and `disk` among
/// them.
fn check_build_volumes(volumes: &[PathBuf], disk: &Path) -> Result<(), String> {
    if volumes.is_empty() {
        return Err("has an empty `build_volumes`; leave it out for `disk` alone".into());
    }
    for volume in volumes {
        check_path("build_volumes", volume)?;
    }
    for (at, volume) in volumes.iter().enumerate() {
        for other in &volumes[at + 1..] {
            if volume.starts_with(other) || other.starts_with(volume) {
                return Err(format!(
                    "has `build_volumes` {} and {}, which are the same folder or one lies \
                     inside the other",
                    volume.display(),
                    other.display()
                ));
            }
            if volume.file_name() == other.file_name() {
                return Err(format!(
                    "has `build_volumes` {} and {}, which end in the same folder name, so a \
                     hold that names a volume by it would name both",
                    volume.display(),
                    other.display()
                ));
            }
        }
    }
    if !volumes.iter().any(|volume| volume == disk) {
        return Err(format!(
            "has `build_volumes` without `disk` ({}): the lock root and every run's output lie \
             on `disk`, so list it among the build volumes too",
            disk.display()
        ));
    }
    Ok(())
}

/// The refusal of a config that still names lanes in tables.
pub const OLD_LANE_TABLES: &str = "has `[holders]` or `[notices.*]` tables, which this service no \
     longer reads; a lane is known by its own folder: delete those tables and set \
     `lane_notice_card`";

/// Checks the notice destination at `key` (`operators.<name>`): a session and a card, each a
/// plain word.
pub(super) fn check_assignment(key: &str, assignment: &Assignment) -> Result<(), String> {
    if !valid_holder(&assignment.session) {
        return Err(format!(
            "has `{key}.session` {:?}, which is not 1 to 64 of [A-Za-z0-9._-] starting with no \
             '-'",
            assignment.session
        ));
    }
    check_card(&format!("{key}.card"), &assignment.card)
}

/// Checks the board card at `key`: 1 to 128 of `[A-Za-z0-9._-]`, starting with no `-`.
fn check_card(key: &str, card: &str) -> Result<(), String> {
    if !valid_key(card) || card.starts_with('-') {
        return Err(format!(
            "has `{key}` {card:?}, which is not 1 to 128 of [A-Za-z0-9._-] starting with no '-'"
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
gate_marker = "/Volumes/FixtureDisk/gate-e2e-running"
state_dir = "/Volumes/HyllaBuild/heavy-queue"
path = "/opt/local/bin:/usr/bin:/bin"
cargo = "/opt/cargo/bin/cargo"
node_bin = "/opt/node/bin"
ci_jobs = ["lint", "frontend-static"]
lane_notice_card = "lanes-card"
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
        let gate = "/Volumes/FixtureDisk/gate-e2e-running";
        let text = format!(
            "run_env = \"operator\"\n{GOOD}\n[operators.orch]\nsession = \"orch-session\"\n\
             card = \"orch-card\"\n\n{}{}{}",
            job("beside", gate, "max_secs = 10800\nbeside = true"),
            job("strict", gate, "max_secs = 3600"),
            job("other", "/Volumes/FixtureDisk/other", "max_secs = 86400"),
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
    fn the_weight_cap_and_the_memory_holds_default_and_are_checked() {
        let config = Config::parse(GOOD).unwrap();
        assert_eq!(
            (config.max_weight, config.hold_pressure, config.max_swap_pct),
            (12, HoldPressure::Warn, 90),
            "absent keys give the defaults"
        );
        // A case name, the config line, and the error's key, or none when the line parses.
        let cases = [
            (
                "a cap under the heaviest run",
                "max_weight = 5",
                Some("max_weight"),
            ),
            ("the heaviest run alone", "max_weight = 6", None),
            ("the largest cap", "max_weight = 48", None),
            (
                "a cap over the range",
                "max_weight = 49",
                Some("max_weight"),
            ),
            ("only critical holds", "hold_pressure = \"critical\"", None),
            ("warn holds", "hold_pressure = \"warn\"", None),
            (
                "not a level",
                "hold_pressure = \"bad\"",
                Some("hold_pressure"),
            ),
            ("no swap at all", "max_swap_pct = 0", Some("max_swap_pct")),
            ("the swap hold off", "max_swap_pct = 100", None),
            ("over a whole", "max_swap_pct = 101", Some("max_swap_pct")),
        ];
        for (case, line, refused) in cases {
            let parsed = Config::parse(&format!("{line}\n{GOOD}"));
            match refused {
                Some(key) => {
                    let err = parsed.unwrap_err();
                    assert!(err.contains(key), "{case}: {err}");
                }
                None => assert!(parsed.is_ok(), "{case}: {parsed:?}"),
            }
        }
        let set = Config::parse(&format!(
            "max_weight = 20\nhold_pressure = \"critical\"\nmax_swap_pct = 75\n{GOOD}"
        ))
        .unwrap();
        assert_eq!(
            (set.max_weight, set.hold_pressure, set.max_swap_pct),
            (20, HoldPressure::Critical, 75)
        );
    }

    #[test]
    fn the_run_limit_beside_a_job_defaults_to_two_and_stays_within_max_runs() {
        let config = Config::parse(GOOD).unwrap();
        assert_eq!(config.max_runs_beside_job, None, "an old config names none");
        assert_eq!(config.max_runs_beside_job(), DEFAULT_MAX_RUNS_BESIDE_JOB);
        assert_eq!(DEFAULT_MAX_RUNS_BESIDE_JOB, 2);
        let one = Config::parse(&format!("max_runs = 1\n{GOOD}")).unwrap();
        assert_eq!(
            one.max_runs_beside_job(),
            1,
            "a lower max_runs bounds the default"
        );
        for (text, want) in [
            ("max_runs_beside_job = 1", 1),
            ("max_runs_beside_job = 4", 4),
            ("max_runs = 6\nmax_runs_beside_job = 3", 3),
        ] {
            let set = Config::parse(&format!("{text}\n{GOOD}")).unwrap();
            assert_eq!(set.max_runs_beside_job(), want, "{text}");
        }
        for bad in [
            "max_runs_beside_job = 0",
            "max_runs_beside_job = 5",
            "max_runs = 2\nmax_runs_beside_job = 3",
        ] {
            let err = Config::parse(&format!("{bad}\n{GOOD}")).unwrap_err();
            assert!(err.contains("`max_runs_beside_job`"), "{bad}: {err}");
            assert!(err.contains("not a whole number from 1 to"), "{bad}: {err}");
        }
        let err = Config::parse(&format!("max_runs_beside_job = -1\n{GOOD}")).unwrap_err();
        assert!(err.contains("max_runs_beside_job"), "{err}");
    }

    #[test]
    fn a_durability_key_is_refused_as_unknown() {
        for word in ["\"full\"", "\"tests-skip\""] {
            let err = Config::parse(&format!("durability = {word}\n{GOOD}")).unwrap_err();
            assert!(err.contains("durability"), "{word}: {err}");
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
    fn the_warning_keys_default_and_are_refused_outside_10_to_86400() {
        let config = Config::parse(GOOD).unwrap();
        assert_eq!(config.run_warn_secs, DEFAULT_RUN_WARN_SECS);
        assert_eq!(config.leftover_warn_secs, DEFAULT_LEFTOVER_WARN_SECS);
        assert_eq!(config.leftover_stop_secs, Some(DEFAULT_LEFTOVER_STOP_SECS));
        assert_eq!(config.operator_warn_secs, DEFAULT_OPERATOR_WARN_SECS);
        assert_eq!(
            (
                DEFAULT_RUN_WARN_SECS,
                DEFAULT_LEFTOVER_WARN_SECS,
                DEFAULT_LEFTOVER_STOP_SECS,
                DEFAULT_OPERATOR_WARN_SECS
            ),
            (2_100, 300, 300, 4_200),
            "35 minutes, 5, 5 and 70"
        );
        let off = Config::parse(&format!("leftover_stop_secs = 0\n{GOOD}")).unwrap();
        assert_eq!(off.leftover_stop_secs, None, "0 turns the stop off");
        let keys = [
            "run_warn_secs",
            "leftover_warn_secs",
            "leftover_stop_secs",
            "operator_warn_secs",
        ];
        for key in keys {
            for secs in [10, 600, 86_400] {
                let set = Config::parse(&format!("{key} = {secs}\n{GOOD}")).unwrap();
                let got = match key {
                    "run_warn_secs" => Some(set.run_warn_secs),
                    "leftover_warn_secs" => Some(set.leftover_warn_secs),
                    "operator_warn_secs" => Some(set.operator_warn_secs),
                    _ => set.leftover_stop_secs,
                };
                assert_eq!(got, Some(secs), "{key}");
            }
            let refused: &[u64] = if key == "leftover_stop_secs" {
                &[9, 86_401]
            } else {
                &[0, 9, 86_401]
            };
            for &secs in refused {
                let err = Config::parse(&format!("{key} = {secs}\n{GOOD}")).unwrap_err();
                assert!(
                    err.contains(&format!("`{key}` {secs}")) && err.contains("10 to 86400"),
                    "{key} {secs}: {err}"
                );
            }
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
        assert_eq!(config.lane_notice_card, "lanes-card");
        assert_eq!(
            config.assignment("wt-ada"),
            Assignment {
                session: "wt-ada".into(),
                card: "lanes-card".into(),
            }
        );
    }

    #[test]
    fn build_volumes_default_to_disk_and_take_a_list_of_separate_absolute_folders() {
        let old = Config::parse(GOOD).unwrap();
        assert_eq!(
            old.build_volumes, None,
            "a config without the key reads as before"
        );
        assert_eq!(old.build_volumes(), [PathBuf::from("/Volumes/HyllaBuild")]);
        let two = r#"build_volumes = ["/Volumes/HyllaBuild", "/Volumes/FixtureDisk"]"#;
        let config = Config::parse(&format!("{two}\n{GOOD}")).unwrap();
        assert_eq!(
            config.build_volumes(),
            ["/Volumes/HyllaBuild", "/Volumes/FixtureDisk"].map(PathBuf::from)
        );
        assert_eq!(config.disk, PathBuf::from("/Volumes/HyllaBuild"));
        for (line, refusal) in [
            ("build_volumes = []", "has an empty `build_volumes`"),
            (
                r#"build_volumes = ["Volumes/FixtureDisk"]"#,
                "not an absolute path",
            ),
            (
                r#"build_volumes = ["/Volumes/../FixtureDisk"]"#,
                "contains `..`",
            ),
            (
                r#"build_volumes = ["/Users/u/.cargo/target"]"#,
                "lies in a .cargo folder",
            ),
            (
                r#"build_volumes = ["/Volumes/FixtureDisk", "/Volumes/FixtureDisk"]"#,
                "the same folder or one lies inside the other",
            ),
            (
                r#"build_volumes = ["/Volumes/FixtureDisk", "/Volumes/FixtureDisk/lanes"]"#,
                "the same folder or one lies inside the other",
            ),
            (
                r#"build_volumes = ["/Volumes/HyllaBuild", "/Volumes/Other/HyllaBuild"]"#,
                "which end in the same folder name",
            ),
            (
                r#"build_volumes = "/Volumes/FixtureDisk""#,
                "cannot be parsed",
            ),
        ] {
            let err = Config::parse(&format!("{line}\n{GOOD}")).unwrap_err();
            assert!(err.contains(refusal), "{line}: {err}");
        }
        let line = r#"build_volumes = ["/Volumes/FixtureDisk"]"#;
        let err = Config::parse(&format!("{line}\n{GOOD}")).unwrap_err();
        assert_eq!(
            err,
            "has `build_volumes` without `disk` (/Volumes/HyllaBuild): the lock root and every \
             run's output lie on `disk`, so list it among the build volumes too"
        );
    }

    #[test]
    fn an_old_config_with_holders_or_notices_fails_with_one_sentence() {
        for table in [
            "[holders]\nada = \"/repo/lanes/wt-ada\"\n",
            "[notices.ada]\nsession = \"ada-session\"\ncard = \"lane-ada\"\n",
            "[holders]\n\n[notices]\n",
        ] {
            let err = Config::parse(&format!("{GOOD}\n{table}")).unwrap_err();
            assert_eq!(err, OLD_LANE_TABLES, "{table}");
        }
        assert!(OLD_LANE_TABLES.contains("delete those tables"));
    }

    #[test]
    fn lane_notice_card_is_required() {
        let without = with("lane_notice_card = \"lanes-card\"\n", "");
        let err = Config::parse(&without).unwrap_err();
        assert!(err.contains("lane_notice_card"), "{err}");
    }

    #[test]
    fn an_operator_assignment_needs_both_keys_and_no_other() {
        let operator =
            |body: &str| format!("run_env = \"operator\"\n{GOOD}\n[operators.orch]\n{body}");
        let err = Config::parse(&operator("session = \"orch\"\n")).unwrap_err();
        assert!(err.contains("missing field `card`"), "{err}");
        let err = Config::parse(&operator(
            "session = \"orch\"\ncard = \"c\"\nto = \"orch\"\n",
        ))
        .unwrap_err();
        assert!(err.contains("unknown field `to`"), "{err}");
        let config = Config::parse(&operator("session = \"orch-s\"\ncard = \"c\"\n")).unwrap();
        assert_eq!(
            config.assignment("orch"),
            Assignment {
                session: "orch-s".into(),
                card: "c".into(),
            }
        );
    }

    #[test]
    fn a_session_or_card_outside_its_charset_is_refused() {
        let long_session = format!("session = \"{}\"", "s".repeat(65));
        let long_card = format!("card = \"{}\"", "c".repeat(129));
        let operator =
            |body: &str| format!("run_env = \"operator\"\n{GOOD}\n[operators.orch]\n{body}");
        for (body, field) in [
            (format!("{long_session}\ncard = \"c\""), "session"),
            (format!("session = \"s\"\n{long_card}"), "card"),
            ("session = \"a da\"\ncard = \"c\"".into(), "session"),
            ("session = \"-ada\"\ncard = \"c\"".into(), "session"),
            ("session = \"\"\ncard = \"c\"".into(), "session"),
            ("session = \"s\"\ncard = \"lane/ada\"".into(), "card"),
            ("session = \"s\"\ncard = \"-lane\"".into(), "card"),
            ("session = \"s\"\ncard = \"\"".into(), "card"),
        ] {
            let err = Config::parse(&operator(&body)).unwrap_err();
            assert!(
                err.contains(&format!("operators.orch.{field}")),
                "{body}: {err}"
            );
        }
        for card in ["lane/ada", "-lane", ""] {
            let err = Config::parse(&with(
                "lane_notice_card = \"lanes-card\"",
                &format!("lane_notice_card = {card:?}"),
            ))
            .unwrap_err();
            assert!(err.contains("`lane_notice_card`"), "{card}: {err}");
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
            "lane_notice_card = ",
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
            r#"path = "/opt/local/bin:/usr/bin:/bin""#,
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

    /// A list of only a checkout job is refused naming it; the plain jobs beside it parse.
    #[test]
    fn a_checkout_job_alone_on_ci_jobs_fails_to_parse_naming_it_and_plain_jobs_parse() {
        let list = r#"ci_jobs = ["lint", "frontend-static"]"#;
        for job in [
            "tauri-suites",
            "real-app",
            "timing",
            "release-check",
            "nightly",
        ] {
            let err = Config::parse(&with(list, &format!("ci_jobs = [\"{job}\"]"))).unwrap_err();
            assert!(
                err.contains(&format!("the ci-job \"{job}\"")),
                "{job}: {err}"
            );
            assert!(err.contains("holds the gate's checkout"), "{job}: {err}");
        }
        let config = Config::parse(&with(list, list)).unwrap();
        assert_eq!(config.ci_jobs, ["lint", "frontend-static"]);
    }

    #[test]
    fn a_ci_job_name_outside_its_charset_is_refused() {
        for job in ["Lint", "-x", ""] {
            let err = Config::parse(&with(r#""lint", "#, &format!("\"{job}\", "))).unwrap_err();
            assert!(err.contains("not a job name"), "{job:?}: {err}");
        }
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
                "path = \"/opt/local/bin:/usr/bin:/bin\"",
                "path = \"/opt/local/bin:/Users/u/.cargo/bin:/bin\"",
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
}
